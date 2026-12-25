use crate::theme::{self, BORDER, FIELD, INK, MUTED, SEP, TEAL, dialog_header, rgb, text};
use eframe::egui::*;
use embedded_lab::desktop::{
    Board, Setting,
    ports::{Inventory, Port, discover},
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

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
        (0x2341 | 0x2a03, 0x8036) => "Arduino Leonardo",
        (0x2341 | 0x2a03, 0x0036) => "Leonardo bootloader",
        (0x2341 | 0x2a03, 0x8037 | 0x8237) => "Arduino Micro",
        (0x2341 | 0x2a03, 0x0037 | 0x0237) => "Micro bootloader",
        (0x2341, 0x0070) => "Arduino Nano ESP32",
        (0x2341 | 0x2a03, _) => "Arduino USB-CDC",
        (0x2886, 0x0056 | 0x8056 | 0x0063 | 0x8063) => "Seeed XIAO ESP32-S3",
        (0x1a86, 0x7523) | (0x1a86, 0x5523) | (0x1a86, 0x55d4) => "CH340 USB-Serial",
        (0x10c4, 0xea60) | (0x10c4, 0xea70) => "CP210x USB-UART",
        (0x0403, _) => "FTDI USB-Serial",
        (0x303a, 0x1001) => "ESP32 built-in USB",
        (0x303a, 0x1002) => "ESP USB Bridge",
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

/// Why the Serial monitor stays empty on this port, if the settings of the board send Serial elsewhere.
pub fn serial_hint(board: Board, port: &Port) -> Option<&'static str> {
    let native = port.vendor == 0x303a && port.product != 0x1002;
    if board.only_native_usb() {
        // Sketches from other programs can provide the port under the name of the board.
        let own = native || matches!(friendly_bridge(port), "Arduino Nano ESP32" | "Seeed XIAO ESP32-S3");
        return (!own).then_some(
            "Serial goes to the USB of the board, not to this port. Use Serial0 in the sketch for the pins RX and TX.",
        );
    }
    let built_in = board.chosen(Setting::Serial)?.id == "cdc";
    match (built_in, native) {
        (false, true) => Some(
            "Serial goes to the USB-UART chip, not to this port. To see it here, set Serial to Built-in USB in the board settings before the upload.",
        ),
        (true, false) => Some(
            "Serial goes to the built-in USB, not to this port. To see it here, set Serial to USB-UART chip in the board settings before the upload.",
        ),
        _ => None,
    }
}

pub fn modal_header(ui: &mut Ui, width: f32, title: &str, right_hint: Option<&str>, icon: HeaderIcon) {
    let header = dialog_header(ui, width, 41.);
    let p = ui.painter();
    let at = |x, y| header.min + vec2(x, y);
    let color = match icon {
        HeaderIcon::Upload | HeaderIcon::Serial => TEAL,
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
                    let color = if *accent { TEAL } else { INK };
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

/// Destination marks: a diamond for the simulator, a square for a USB board.
#[derive(Clone, Copy)]
pub enum Mark {
    Simulator(Color32),
    Board(Color32),
}

/// Paints a USB board destination mark.
pub fn square(p: &Painter, center: Pos2, color: Color32) {
    p.rect_filled(Rect::from_center_size(center, vec2(6., 6.)), 0., color);
}

/// Paints the simulator destination mark: a small diamond.
pub fn diamond(p: &Painter, center: Pos2, r: f32, color: Color32) {
    let points = vec![center - vec2(0., r), center + vec2(r, 0.), center + vec2(0., r), center - vec2(r, 0.)];
    p.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// One menu row: name, muted right-hand text and, when checked, the board picker's
/// filled highlight and trailing check mark. Returns the row response.
fn menu_row(
    ui: &mut Ui,
    id: Id,
    checked: bool,
    mark: Mark,
    name: &str,
    (right, right_color): (&str, Color32),
    enabled: bool,
) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
    let res = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let row = rect.shrink2(vec2(4., 1.));
    if checked || (enabled && res.hovered()) {
        p.rect_filled(row, 2., if checked { rgb(0x313337) } else { rgb(0x292a2d) });
    }
    let mut right_edge = row.right() - 10.;
    if checked {
        let v = pos2(row.right() - 15., row.center().y);
        p.add(Shape::line(
            vec![v - vec2(5., 0.), v + vec2(-1., 3.), v + vec2(5., -4.)],
            Stroke::new(1.3_f32, MUTED),
        ));
        right_edge -= 22.;
    }
    let right_galley = p.layout_no_wrap(right.to_owned(), FontId::monospace(11.5), right_color);
    let right_x = right_edge - right_galley.size().x;
    p.galley(pos2(right_x, row.center().y - right_galley.size().y / 2.), right_galley, right_color);
    let at = pos2(row.left() + 15., row.center().y);
    match mark {
        Mark::Simulator(color) => diamond(p, at, 4., color),
        Mark::Board(color) => square(p, at, color),
    }
    let name_rect = Rect::from_min_max(pos2(row.left() + 28., row.top()), pos2(right_x - 10., row.bottom()));
    let color = if checked {
        Color32::WHITE
    } else if enabled {
        INK
    } else {
        MUTED
    };
    text(&p.with_clip_rect(name_rect), name_rect.left_center(), Align2::LEFT_CENTER, name, 12.5, color);
    res
}

fn menu_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, SEP);
}

/// Hover details for a USB row; kept out of the menu itself to reduce clutter.
fn port_details(port: &Port) -> String {
    let mut out = format!(
        "{}\n/dev/{}\nUSB {:04x}:{:04x} · {}",
        friendly_bridge(port),
        port.tty,
        port.vendor,
        port.product,
        port.driver.as_deref().unwrap_or("no driver")
    );
    if let Some(serial) = &port.serial {
        out.push_str(&format!("\nSerial {serial}"));
    }
    out
}

/// Live port list for the toolbar menu. Rescans once a second while the menu is shown,
/// never runs two scans at once, and keeps the last list on screen during a rescan.
/// Scans read sysfs only; no tty is opened.
pub struct Watch {
    shown: Option<Scan>,
    scan: Option<Receiver<Scan>>,
    due: Instant,
}

const RESCAN: Duration = Duration::from_secs(1);

impl Watch {
    pub fn new() -> Self {
        Self { shown: None, scan: None, due: Instant::now() }
    }
    /// A fixed list that never rescans, for tests.
    #[cfg(test)]
    pub fn fixed(scan: Scan) -> Self {
        Self { shown: Some(scan), scan: None, due: Instant::now() + Duration::from_secs(3600) }
    }
    /// Rescans on the next frame, keeping the current list until the scan finishes.
    pub fn rescan_now(&mut self) {
        self.due = Instant::now();
    }
    fn tick(&mut self, ctx: &Context) {
        if let Some(rx) = &self.scan {
            let done = match rx.try_recv() {
                Ok(scan) => Some(scan),
                Err(TryRecvError::Disconnected) => Some(Err("Scan interrupted".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(scan) = done {
                self.shown = Some(scan);
                self.scan = None;
                self.due = Instant::now() + RESCAN;
            }
        }
        let now = Instant::now();
        if self.scan.is_none() {
            if now >= self.due {
                match spawn_scan(ctx) {
                    Ok(rx) => self.scan = Some(rx),
                    Err(error) => {
                        self.shown = Some(Err(error));
                        self.due = now + RESCAN;
                    }
                }
            } else {
                // Only scheduled while the menu is drawn, so a closed menu stops polling.
                ctx.request_repaint_after(self.due - now);
            }
        }
    }

    /// Toolbar destination menu: the simulator, then USB ports. Picking only selects a
    /// destination; no port is opened. `current` is the selected port while the
    /// board is the destination. Port details live in each row's hover text.
    pub fn popover(
        &mut self,
        ui: &mut Ui,
        on_sim: bool,
        sim_available: bool,
        current: Option<&Port>,
    ) -> Option<Pick> {
        self.tick(ui.ctx());
        let width = 264.;
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(0., 0.);
        let mut picked = None;
        Frame::NONE.inner_margin(Margin::symmetric(0, 4)).show(ui, |ui| {
            ui.set_width(width);
            let sim = menu_row(
                ui,
                ui.id().with("port-pop-sim"),
                on_sim,
                Mark::Simulator(if sim_available { theme::SIM } else { MUTED }),
                "Simulator",
                (if sim_available { "" } else { "Build only" }, MUTED),
                true,
            );
            if sim
                .on_hover_text(if sim_available {
                    "Offline · nothing touches USB"
                } else {
                    "No simulator for this board"
                })
                .clicked()
            {
                picked = Some(Pick::Simulator);
            }
            menu_separator(ui);
            let warn = rgb(0xdfbf93);
            let note = |ui: &mut Ui, label: &str, color: Color32| {
                let (rect, _) = ui.allocate_exact_size(vec2(width, 30.), Sense::hover());
                text(
                    &ui.painter().with_clip_rect(rect),
                    rect.left_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    label,
                    12.,
                    color,
                );
            };
            match &self.shown {
                None => note(ui, "Scanning…", MUTED),
                Some(Err(error)) => {
                    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.), Sense::hover());
                    text(
                        &ui.painter().with_clip_rect(rect),
                        rect.left_center() + vec2(14., 0.),
                        Align2::LEFT_CENTER,
                        "Scan failed · retrying",
                        12.,
                        Color32::LIGHT_RED,
                    );
                    ui.interact(rect, ui.id().with("port-pop-error"), Sense::hover())
                        .on_hover_text(error.as_str());
                }
                Some(Ok(rows)) => {
                    let complete = !rows.truncated && rows.skipped == 0;
                    if rows.truncated {
                        note(ui, "List incomplete", warn);
                    } else if rows.skipped > 0 {
                        note(ui, &format!("{} unreadable", rows.skipped), warn);
                    } else if rows.ports.is_empty() {
                        note(ui, "No USB boards", MUTED);
                    }
                    ScrollArea::vertical().max_height(208.).show(ui, |ui| {
                        for port in &rows.ports {
                            let valid = complete && port.driver.is_some();
                            let checked = current.is_some_and(|c| c == port);
                            let (right, color) = if port.driver.is_none() {
                                ("No driver", warn)
                            } else {
                                (port.tty.as_str(), MUTED)
                            };
                            let row = menu_row(
                                ui,
                                ui.id().with(("port-pop-row", &port.tty)),
                                checked,
                                Mark::Board(if valid { TEAL } else { warn }),
                                friendly_bridge(port),
                                (right, color),
                                valid,
                            );
                            let details = port_details(port);
                            let row = if valid {
                                row.on_hover_text(details)
                            } else {
                                row.on_hover_text(format!(
                                    "{details}\n\nCheck the driver. The list updates every second."
                                ))
                            };
                            if valid && row.clicked() {
                                picked = Some(Pick::Port(port.clone()));
                            }
                        }
                    });
                }
            }
        });
        picked
    }
}

fn spawn_scan(ctx: &Context) -> Result<Receiver<Scan>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("usb-inventory".into())
        .spawn(move || {
            let _ = tx.send(discover().map_err(|e| e.to_string()));
            ctx.request_repaint();
        })
        .map(|_| rx)
        .map_err(|e| e.to_string())
}

pub enum Ports {
    Loading(Receiver<Scan>),
    Ready(Scan),
}

impl Ports {
    pub fn load(ctx: &Context) -> Self {
        match spawn_scan(ctx) {
            Ok(rx) => Self::Loading(rx),
            Err(e) => Self::Ready(Err(e)),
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
                            .stroke(Stroke::new(1_f32, if is_current { TEAL } else { BORDER }))
                            .corner_radius(3)
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.strong(friendly_bridge(port));
                                    ui.label(RichText::new(format!("/dev/{}", port.tty)).monospace().color(TEAL));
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

#[test]
fn watch_keeps_the_last_list_until_a_rescan_finishes() {
    let ctx = Context::default();
    let list = |tty: &str| {
        Ok(Inventory {
            ports: vec![Port {
                tty: tty.into(),
                vendor: 1,
                product: 2,
                driver: Some("d".into()),
                serial: None,
                connection: None,
            }],
            skipped: 0,
            truncated: false,
        })
    };
    let shown = |watch: &Watch| match &watch.shown {
        Some(Ok(rows)) => rows.ports.first().map(|p| p.tty.clone()),
        Some(Err(error)) => Some(error.clone()),
        None => None,
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let far = Instant::now() + Duration::from_secs(3600);
    let mut watch = Watch { shown: Some(list("ttyUSB0")), scan: Some(rx), due: far };
    // A scan in flight keeps the old rows and never starts a second scan.
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("ttyUSB0"));
    assert!(watch.scan.is_some());
    assert!(tx.send(list("ttyACM0")).is_ok());
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("ttyACM0"));
    assert!(watch.scan.is_none());
    let wait = watch.due.saturating_duration_since(Instant::now());
    assert!(wait > Duration::from_millis(900) && wait <= RESCAN, "{wait:?}");
    // Before the deadline nothing is scanned.
    watch.tick(&ctx);
    assert!(watch.scan.is_none());
    // A finished scanner that never answered is reported, then retried later.
    let (tx, rx) = mpsc::sync_channel::<Scan>(1);
    drop(tx);
    watch.scan = Some(rx);
    watch.tick(&ctx);
    assert_eq!(shown(&watch).as_deref(), Some("Scan interrupted"));
    assert!(watch.scan.is_none() && watch.due > Instant::now());
    watch.rescan_now();
    assert!(watch.due <= Instant::now());
}
