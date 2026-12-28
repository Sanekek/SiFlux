use crate::theme::{self, AMBER, INK, MUTED, SEP, TEAL, dialog_close, dialog_header, rgb, text};
use eframe::egui::*;
use embedded_lab::desktop::{
    Board, Setting,
    ports::{Inventory, Port, discover},
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

type Scan = Result<Inventory, String>;

pub const MODAL_WIDTH: f32 = 480.;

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

/// Shared modal header for device dialogs. Returns `(header_rect, close_clicked)`.
pub fn modal_header(
    ui: &mut Ui,
    width: f32,
    title: &str,
    subtitle: Option<&str>,
    icon: HeaderIcon,
    closable: bool,
) -> (Rect, bool) {
    modal_header_reserved(ui, width, title, subtitle, icon, closable, if closable { 44. } else { 16. })
}

fn modal_header_reserved(
    ui: &mut Ui,
    width: f32,
    title: &str,
    subtitle: Option<&str>,
    icon: HeaderIcon,
    closable: bool,
    right_reserve: f32,
) -> (Rect, bool) {
    let header = dialog_header(ui, width, 40.);
    let p = ui.painter();
    let at = |x, y| header.min + vec2(x, y);
    let color = match icon {
        HeaderIcon::Upload | HeaderIcon::Serial => TEAL,
        HeaderIcon::Warning => AMBER,
        HeaderIcon::Usb => MUTED,
    };
    let stroke = Stroke::new(1.35_f32, color);
    match icon {
        HeaderIcon::Upload => {
            p.line_segment([at(23., 24.5), at(23., 14.)], stroke);
            p.add(Shape::line(vec![at(18.5, 18.5), at(23., 14.), at(27.5, 18.5)], stroke));
            p.line_segment([at(17.5, 27.), at(28.5, 27.)], stroke);
        }
        HeaderIcon::Serial => {
            p.rect_stroke(Rect::from_min_max(at(16., 14.), at(30.5, 26.)), 2., stroke, StrokeKind::Inside);
            p.add(Shape::line(vec![at(19.5, 18.), at(22., 20.), at(19.5, 22.)], stroke));
            p.line_segment([at(24., 22.), at(27.5, 22.)], stroke);
        }
        HeaderIcon::Usb => {
            p.rect_stroke(Rect::from_min_max(at(18.5, 14.), at(28., 21.5)), 1., stroke, StrokeKind::Inside);
            p.line_segment([at(21., 21.5), at(21., 25.5)], stroke);
            p.line_segment([at(25.5, 21.5), at(25.5, 25.5)], stroke);
            p.line_segment([at(23.25, 25.5), at(23.25, 27.5)], stroke);
        }
        HeaderIcon::Warning => {
            p.add(Shape::closed_line(vec![at(23., 13.), at(30.5, 26.5), at(15.5, 26.5)], stroke));
            p.line_segment([at(23., 17.5), at(23., 22.)], stroke);
            p.circle_filled(at(23., 24.3), 0.9, color);
        }
    }
    let title_rect = p.text(at(40., 20.), Align2::LEFT_CENTER, title, FontId::monospace(13.5), INK);
    if let Some(sub) = subtitle {
        let max_w = (header.right() - right_reserve - title_rect.right() - 8.).max(0.);
        if max_w > 24. {
            let shown = theme::fit_label(p, &format!("· {sub}"), &FontId::monospace(11.5), max_w);
            text(
                p,
                pos2(title_rect.right() + 7., header.center().y),
                Align2::LEFT_CENTER,
                &shown,
                11.5,
                rgb(0x7c7f86),
            );
        }
    }
    let closed = closable && dialog_close(ui, header, "Close").clicked();
    (header, closed)
}

/// Quiet neutral 25px modal action button matching the Fusion dark dialog style.
pub fn action_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    let font = FontId::monospace(11.5);
    let galley = ui.painter().layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
    let width = (galley.size().x + 22.).max(68.);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, res) = ui.allocate_exact_size(vec2(width, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    let active = enabled && res.is_pointer_button_down_on();
    let hot = enabled && (res.hovered() || res.has_focus());
    let (fill, stroke, ink) = if !enabled {
        (rgb(0x1a1c20), rgb(0x26282c), rgb(0x5c6068))
    } else if primary {
        if active {
            (rgb(0x23252a), rgb(0x52555c), Color32::WHITE)
        } else if hot {
            (rgb(0x33363c), rgb(0x5a5d64), Color32::WHITE)
        } else {
            (rgb(0x282a2f), rgb(0x45474c), INK)
        }
    } else if active {
        (rgb(0x181a1d), rgb(0x3c3e44), INK)
    } else if hot {
        (rgb(0x27292e), rgb(0x45474d), INK)
    } else {
        (rgb(0x1d1f23), rgb(0x2e3035), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, Stroke::new(1_f32, stroke), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2., galley, ink);
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand) } else { res }
}

/// Framed 1px-divided footer with a fixed 25px action row and rounded bottom corners.
pub fn modal_footer<R>(ui: &mut Ui, width: f32, body: impl FnOnce(&mut Ui) -> R) -> R {
    let (sep, _) = ui.allocate_exact_size(vec2(width, 1.), Sense::hover());
    ui.painter().rect_filled(sep, 0., rgb(0x2b2d31));
    Frame::new()
        .fill(rgb(0x151618))
        .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
        .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(width - 28., 25.), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                ui.spacing_mut().interact_size.y = 25.;
                ui.spacing_mut().button_padding.y = 3.;
                body(ui)
            })
            .inner
        })
        .inner
}

pub fn target_card(ui: &mut Ui, rows: &[(&str, String, bool)]) {
    Frame::new()
        .fill(rgb(0x131416))
        .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            Grid::new("hardware-target-card")
                .num_columns(2)
                .spacing([16., 5.])
                .max_col_width((ui.available_width() - 96.).max(120.))
                .show(ui, |ui| {
                    for (label, value, accent) in rows {
                        ui.label(RichText::new(*label).color(rgb(0x7c7f86)).size(11.5));
                        let color = if *accent { TEAL } else { rgb(0xd6d8dc) };
                        ui.add(Label::new(RichText::new(value).monospace().color(color).size(12.)).wrap())
                            .on_hover_text(value);
                        ui.end_row();
                    }
                });
        });
}

/// Paints a crisp 24×24 refresh icon button inside a modal header, immediately to the left of the close button.
fn header_refresh(ui: &mut Ui, header: Rect, enabled: bool) -> Response {
    let rect = Rect::from_center_size(header.right_center() - vec2(48., 0.), Vec2::splat(24.));
    let res = ui.interact(
        rect,
        ui.id().with("ports-header-refresh"),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, "Refresh"));
    let hot = enabled && (res.hovered() || res.has_focus());
    let p = ui.painter();
    if hot {
        p.rect_filled(rect, 2., rgb(0x2b2d31));
    }
    let fg = if !enabled {
        rgb(0x4b4e54)
    } else if hot {
        INK
    } else {
        rgb(0x85888e)
    };
    let c = rect.center();
    let r = 4.8;
    let pts: Vec<Pos2> = (0..=14)
        .map(|i| {
            let a = -0.35 + (i as f32 / 14.) * std::f32::consts::TAU * 0.78;
            c + vec2(a.cos() * r, a.sin() * r)
        })
        .collect();
    let stroke = Stroke::new(1.3_f32, fg);
    p.add(Shape::line(pts, stroke));
    let tip = c + vec2((-0.35_f32).cos() * r, (-0.35_f32).sin() * r);
    p.add(Shape::line(vec![tip + vec2(-3.2, -0.4), tip, tip + vec2(0.5, -3.2)], stroke));
    let res = res.on_hover_text("Refresh USB ports");
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand) } else { res }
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
    let row = rect;
    let hot = enabled && res.hovered();
    if checked || hot {
        theme::fill_row(ui, row, if hot { theme::HOT } else { rgb(0x313337) });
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
        let mut picked = None;
        theme::edge_rows(ui, |ui| {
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
            let warn = AMBER;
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

enum ScanState {
    Loading(Receiver<Scan>),
    Ready(Scan),
}

/// Interactive USB port picker shared by USB serial ports, Upload sketch, and Connect serial monitor.
pub struct Ports {
    state: ScanState,
    highlighted: Option<String>,
}

/// Outcome of one frame of the shared port picker modal.
pub enum PickerResult {
    Keep,
    Cancel,
    Picked(Port),
}

impl Ports {
    pub fn load(ctx: &Context) -> Self {
        let state = match spawn_scan(ctx) {
            Ok(rx) => ScanState::Loading(rx),
            Err(e) => ScanState::Ready(Err(e)),
        };
        Self { state, highlighted: None }
    }

    #[cfg(test)]
    pub(crate) fn from_scan(scan: Scan) -> Self {
        Self { state: ScanState::Ready(scan), highlighted: None }
    }

    pub fn poll(&mut self) {
        if let ScanState::Loading(rx) = &self.state {
            match rx.try_recv() {
                Ok(rows) => self.state = ScanState::Ready(rows),
                Err(TryRecvError::Disconnected) => self.state = ScanState::Ready(Err("Scan interrupted".into())),
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    fn reload(&mut self, ctx: &Context) {
        let prev = self.highlighted.take();
        *self = Self::load(ctx);
        self.highlighted = prev;
    }

    fn ready(&self) -> bool {
        matches!(self.state, ScanState::Ready(_))
    }

    fn count_label(&self) -> Option<String> {
        match &self.state {
            ScanState::Loading(_) => Some("Scanning…".into()),
            ScanState::Ready(Ok(rows)) => {
                let n = rows.ports.len();
                Some(if n == 1 { "1 port".into() } else { format!("{n} ports") })
            }
            ScanState::Ready(Err(_)) => None,
        }
    }

    /// Standalone `Tools → USB serial ports…` dialog.
    pub fn show(&mut self, ui: &mut Ui, selected: &mut Option<Port>) -> bool {
        let mut clear = false;
        let current = selected.clone();
        let outcome =
            self.show_picker(ui, "USB serial ports", None, HeaderIcon::Usb, "Select", current.as_ref(), |ui| {
                if current.is_some() {
                    if action_button(ui, "Clear target", false, true).clicked() {
                        clear = true;
                    }
                } else {
                    identity_hint(ui);
                }
            });
        if clear {
            *selected = None;
        }
        match outcome {
            PickerResult::Keep => true,
            PickerResult::Cancel => false,
            PickerResult::Picked(port) => {
                *selected = Some(port);
                false
            }
        }
    }

    /// Shared Option A modal: header with port count + refresh + `×`, full-bleed two-line rows,
    /// and a framed footer with custom left slot + `Cancel` + primary action.
    #[allow(clippy::too_many_arguments)]
    pub fn show_picker(
        &mut self,
        ui: &mut Ui,
        title: &str,
        subtitle: Option<&str>,
        icon: HeaderIcon,
        confirm_label: &str,
        current: Option<&Port>,
        footer_left: impl FnOnce(&mut Ui),
    ) -> PickerResult {
        self.poll();
        ui.set_width(MODAL_WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        let count = self.count_label();
        let count_w = count
            .as_deref()
            .map(|c| ui.painter().layout_no_wrap(c.into(), FontId::monospace(11.), MUTED).size().x)
            .unwrap_or(0.);
        let reserve = 74. + count_w;
        let (header, closed) = modal_header_reserved(ui, MODAL_WIDTH, title, subtitle, icon, true, reserve);
        if let Some(count) = &count {
            text(
                ui.painter(),
                header.right_center() - vec2(66., 0.),
                Align2::RIGHT_CENTER,
                count,
                11.,
                rgb(0x7c7f86),
            );
        }
        if header_refresh(ui, header, self.ready()).clicked() {
            self.reload(ui.ctx());
        }

        let mut picked = None;
        let mut confirm_enabled = false;
        let mut highlighted_valid: Option<Port> = None;

        // Keyboard navigation only when no popup (e.g. Baud dropdown) is open; Enter confirms only when no control has focus.
        let popup_open = Popup::is_any_open(ui.ctx());
        let any_focused = ui.ctx().memory(|m| m.focused().is_some());
        let (step, enter, escape) = if popup_open {
            (0, false, false)
        } else {
            ui.input(|i| {
                (
                    i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize,
                    !any_focused && i.key_pressed(Key::Enter),
                    i.key_pressed(Key::Escape),
                )
            })
        };

        match &self.state {
            ScanState::Loading(_) => {
                Frame::NONE.inner_margin(Margin::symmetric(16, 22)).show(ui, |ui| {
                    ui.set_width(MODAL_WIDTH - 32.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        ui.spinner();
                        ui.label(RichText::new("Reading Linux device information…").size(12.).color(MUTED));
                    });
                });
            }
            ScanState::Ready(Err(error)) => {
                Frame::NONE.inner_margin(Margin::symmetric(16, 16)).show(ui, |ui| {
                    ui.set_width(MODAL_WIDTH - 32.);
                    ui.add(
                        Label::new(
                            RichText::new(format!("Could not list USB serial ports. {error}"))
                                .size(12.)
                                .color(Color32::LIGHT_RED),
                        )
                        .wrap(),
                    );
                });
            }
            ScanState::Ready(Ok(rows)) => {
                let complete = !rows.truncated && rows.skipped == 0;
                // Keep highlight pointed at a live row; prefer current target, else first valid port.
                let still_there =
                    self.highlighted.as_ref().is_some_and(|h| rows.ports.iter().any(|p| &p.tty == h));
                if !still_there {
                    self.highlighted = current
                        .and_then(|c| rows.ports.iter().find(|p| *p == c))
                        .or_else(|| rows.ports.iter().find(|p| complete && p.driver.is_some()))
                        .or_else(|| rows.ports.first())
                        .map(|p| p.tty.clone());
                }
                if step != 0 && !rows.ports.is_empty() {
                    let cur_idx = self
                        .highlighted
                        .as_ref()
                        .and_then(|h| rows.ports.iter().position(|p| &p.tty == h))
                        .unwrap_or(0);
                    let next = (cur_idx as isize + step).rem_euclid(rows.ports.len() as isize) as usize;
                    self.highlighted = Some(rows.ports[next].tty.clone());
                }

                if rows.truncated || rows.skipped > 0 {
                    Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(223, 191, 147, 18))
                        .inner_margin(Margin::symmetric(16, 8))
                        .show(ui, |ui| {
                            ui.set_width(MODAL_WIDTH - 32.);
                            ui.spacing_mut().item_spacing.y = 3.;
                            if rows.truncated {
                                ui.add(
                                    Label::new(
                                        RichText::new("Scan limit reached. The list is incomplete.")
                                            .size(11.5)
                                            .color(AMBER),
                                    )
                                    .wrap(),
                                );
                            }
                            if rows.skipped > 0 {
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "Skipped {} due to missing or unreadable data. Refresh to retry.",
                                            rows.skipped
                                        ))
                                        .size(11.5)
                                        .color(AMBER),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    if !rows.ports.is_empty() {
                        let (sep, _) = ui.allocate_exact_size(vec2(MODAL_WIDTH, 1.), Sense::hover());
                        ui.painter().rect_filled(sep, 0., rgb(0x2b2d31));
                    }
                }

                if rows.ports.is_empty() && !rows.truncated && rows.skipped == 0 {
                    Frame::NONE.inner_margin(Margin::symmetric(16, 26)).show(ui, |ui| {
                        ui.set_width(MODAL_WIDTH - 32.);
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 5.;
                            ui.label(RichText::new("No USB boards found").size(12.5).color(rgb(0xcfd1d5)));
                            ui.label(
                                RichText::new("Check the USB cable and Linux driver, then click Refresh.")
                                    .size(11.)
                                    .color(rgb(0x7c7f86)),
                            );
                        });
                    });
                } else if !rows.ports.is_empty() {
                    let max_h = (ui.ctx().content_rect().height() * 0.42).clamp(160., 280.);
                    ScrollArea::vertical()
                        .id_salt("usb-ports-list")
                        .max_height(max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(MODAL_WIDTH);
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for (idx, port) in rows.ports.iter().enumerate() {
                                let valid = complete && port.driver.is_some();
                                let is_sel = self.highlighted.as_deref() == Some(port.tty.as_str());
                                let is_cur = current.is_some_and(|c| c == port);
                                if is_sel && valid {
                                    confirm_enabled = true;
                                    highlighted_valid = Some(port.clone());
                                }
                                let (rect, res) = ui.allocate_exact_size(vec2(MODAL_WIDTH, 48.), Sense::CLICK);
                                if step != 0 && is_sel {
                                    res.scroll_to_me(None);
                                }
                                let hot = res.hovered();
                                let p = ui.painter();
                                if is_sel {
                                    p.rect_filled(rect, 0., theme::HOT);
                                } else if hot {
                                    p.rect_filled(rect, 0., rgb(0x222429));
                                }
                                if idx + 1 < rows.ports.len() {
                                    p.hline(
                                        rect.x_range(),
                                        rect.bottom() - 0.5,
                                        Stroke::new(1_f32, rgb(0x222428)),
                                    );
                                }

                                // Left status square
                                square(
                                    p,
                                    pos2(rect.left() + 19., rect.center().y),
                                    if valid { TEAL } else { AMBER },
                                );

                                // Right: /dev/tty... + active teal dot slot
                                let dot_x = rect.right() - 19.;
                                if is_cur {
                                    p.circle_filled(pos2(dot_x, rect.center().y), 3., TEAL);
                                }
                                let tty_label = format!("/dev/{}", port.tty);
                                let tty_color = if !valid {
                                    rgb(0x7c7f86)
                                } else if is_sel {
                                    INK
                                } else {
                                    MUTED
                                };
                                let tty_g = p.layout_no_wrap(tty_label, FontId::monospace(11.5), tty_color);
                                let tty_x = dot_x - 11. - tty_g.size().x;
                                p.galley(pos2(tty_x, rect.center().y - tty_g.size().y / 2.), tty_g, tty_color);

                                // Left two-line text clipped cleanly before /dev/tty
                                let text_left = rect.left() + 32.;
                                let max_text_w = (tty_x - text_left - 12.).max(40.);
                                let name_color = if !valid {
                                    rgb(0x9b9fa6)
                                } else if is_sel {
                                    Color32::WHITE
                                } else {
                                    INK
                                };
                                let name_shown = theme::fit_label(
                                    p,
                                    friendly_bridge(port),
                                    &FontId::monospace(12.5),
                                    max_text_w,
                                );
                                text(
                                    p,
                                    pos2(text_left, rect.top() + 16.),
                                    Align2::LEFT_CENTER,
                                    &name_shown,
                                    12.5,
                                    name_color,
                                );

                                let (meta, meta_color) = match &port.driver {
                                    Some(driver) => {
                                        let m = match &port.serial {
                                            Some(serial) => {
                                                format!(
                                                    "{:04x}:{:04x} · {driver} · {serial}",
                                                    port.vendor, port.product
                                                )
                                            }
                                            None => format!("{:04x}:{:04x} · {driver}", port.vendor, port.product),
                                        };
                                        (m, if is_sel { rgb(0xa7b8d0) } else { rgb(0x7c7f86) })
                                    }
                                    None => {
                                        (format!("{:04x}:{:04x} · No driver", port.vendor, port.product), AMBER)
                                    }
                                };
                                let meta_shown = theme::fit_label(p, &meta, &FontId::monospace(11.), max_text_w);
                                text(
                                    p,
                                    pos2(text_left, rect.top() + 33.),
                                    Align2::LEFT_CENTER,
                                    &meta_shown,
                                    11.,
                                    meta_color,
                                );

                                let tip = if valid {
                                    port_details(port)
                                } else {
                                    format!(
                                        "{}\n\nCheck the driver and refresh the full port list.",
                                        port_details(port)
                                    )
                                };
                                let res = res.on_hover_text(tip);
                                let res = if valid { res.on_hover_cursor(CursorIcon::PointingHand) } else { res };
                                if res.clicked() {
                                    self.highlighted = Some(port.tty.clone());
                                }
                                if valid && res.double_clicked() {
                                    picked = Some(port.clone());
                                }
                            }
                        });
                }
            }
        }

        // Footer
        let (cancelled, confirmed) = modal_footer(ui, MODAL_WIDTH, |ui| {
            footer_left(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let confirm = action_button(ui, confirm_label, true, confirm_enabled)
                    .on_disabled_hover_text("Select a ready USB port or refresh the full port list.")
                    .clicked();
                let cancel = action_button(ui, "Cancel", false, true).clicked();
                (cancel, confirm)
            })
            .inner
        });

        if closed || cancelled || escape {
            return PickerResult::Cancel;
        }
        if let Some(port) = picked {
            return PickerResult::Picked(port);
        }
        if (confirmed || enter)
            && let Some(port) = highlighted_valid
        {
            return PickerResult::Picked(port);
        }
        PickerResult::Keep
    }
}

/// Subtle footer hint reminding that USB metadata is self-reported.
pub fn identity_hint(ui: &mut Ui) {
    ui.label(RichText::new("USB IDs don’t verify board identity").size(10.5).color(rgb(0x6f737b)))
        .on_hover_text("USB details cannot verify a board’s identity.");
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

#[test]
fn port_picker_highlights_hides_missing_serial_and_blocks_driverless_ports() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let ch340 = Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    };
    let esp = Port {
        tty: "ttyACM0".into(),
        vendor: 0x303a,
        product: 0x1001,
        driver: Some("cdc_acm".into()),
        serial: Some("34:85:18:A1:2C:04".into()),
        connection: None,
    };
    let no_driver = Port {
        tty: "ttyUSB1".into(),
        vendor: 0x067b,
        product: 0x2303,
        driver: None,
        serial: None,
        connection: None,
    };
    let mut ports = Ports::from_scan(Ok(Inventory {
        ports: vec![ch340.clone(), esp.clone(), no_driver.clone()],
        skipped: 0,
        truncated: false,
    }));
    let mut selected = Some(ch340.clone());
    let run = |ports: &mut Ports, selected: &mut Option<Port>, events: Vec<Event>| {
        let mut keep = true;
        let output = ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 600.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    keep = ports.show(ui, selected);
                });
            },
        );
        let texts: Vec<(String, Rect)> = output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) if !t.galley.elided => {
                    Some((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size())))
                }
                _ => None,
            })
            .collect();
        (keep, texts)
    };
    let (_, labels) = run(&mut ports, &mut selected, vec![]);
    let joined: String = labels.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("\n");
    for expected in
        ["USB serial ports", "3 ports", "CH340 USB-Serial", "34:85:18:A1:2C:04", "No driver", "Clear target"]
    {
        assert!(joined.contains(expected), "{expected} missing from {joined}");
    }
    assert!(!joined.contains("Unavailable"), "missing serial numbers stay hidden: {joined}");

    // Clicking the driverless row highlights it and disables Select.
    let bad_pos = labels.iter().find(|(s, _)| s == "Prolific USB-Serial").unwrap().1.center();
    let (keep, labels) = run(&mut ports, &mut selected, crate::tests::click_events(bad_pos).to_vec());
    assert!(keep);
    let sel_pos = labels.iter().find(|(s, _)| s == "Select").unwrap().1.center();
    let (keep, _) = run(&mut ports, &mut selected, crate::tests::click_events(sel_pos).to_vec());
    assert!(keep && selected.as_ref() == Some(&ch340), "driverless port cannot be selected");

    // ArrowUp moves highlight to ESP32 built-in USB, and Enter picks it.
    let (keep, _) = run(&mut ports, &mut selected, vec![crate::tests::key(Key::ArrowUp, Modifiers::NONE)]);
    assert!(keep);
    let (keep, _) = run(&mut ports, &mut selected, vec![crate::tests::key(Key::Enter, Modifiers::NONE)]);
    assert!(!keep && selected.as_ref() == Some(&esp));

    // Clear target clears the active port.
    let (keep, labels) = run(&mut ports, &mut selected, vec![]);
    assert!(keep);
    let clear_pos = labels.iter().find(|(s, _)| s == "Clear target").unwrap().1.center();
    let (keep, _) = run(&mut ports, &mut selected, crate::tests::click_events(clear_pos).to_vec());
    assert!(keep && selected.is_none());
}
