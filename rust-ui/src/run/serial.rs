use super::*;
use embedded_lab::desktop::{EspUartMode, UART_MESSAGE_LIMIT, UartStatus, esp_uart_mode};
use std::fmt::Write;

const ACCENT: Color32 = rgb(0xabc7e6);

const BAUD_RATES: &[u32] = &[
    50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 14400, 19200, 28800, 31250, 38400, 56000,
    57600, 74880, 115200, 128000, 153600, 230400, 250000, 256000, 460800, 500000, 576000, 921600, 1000000,
    1500000, 2000000, 3000000, 4000000,
];

fn baud_picker(ui: &mut Ui, baud: &mut u32, draft: &mut String, physical_linux: bool) {
    #[cfg(target_os = "linux")]
    let supported = |rate: u32| !physical_linux || embedded_lab::desktop::ports::monitor::is_supported_baud(rate);
    #[cfg(not(target_os = "linux"))]
    let supported = |_: u32| {
        let _ = physical_linux;
        true
    };
    ComboBox::from_id_salt("serial-baud")
        .width(114.)
        .height(360.)
        .selected_text(format!("{baud} baud"))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.set_width(332.);
            ui.horizontal(|ui| {
                let field = ui
                    .add(TextEdit::singleline(draft).hint_text("Custom baud").desired_width(210.).char_limit(32));
                let parsed = draft.trim().parse::<std::num::NonZeroU32>().ok();
                let rate = parsed.filter(|r| supported(r.get()));
                let apply = ui.add_enabled(rate.is_some(), Button::new("Apply")).clicked();
                if let Some(rate) = rate {
                    if apply || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                        *baud = rate.get();
                        draft.clear();
                        ui.close();
                    }
                } else if !draft.is_empty() {
                    let tip = if parsed.is_some() {
                        "Unsupported Linux baud rate. Choose a standard rate such as 9600 or 115200."
                    } else {
                        "Enter a whole number from 1 to 4,294,967,295"
                    };
                    field.on_hover_text(tip);
                    ui.colored_label(Color32::LIGHT_RED, "!");
                }
            });
            ui.separator();
            // Leave the custom rate and Apply outside the scrolling presets.
            ui.spacing_mut().scroll = style::ScrollStyle::solid();
            ui.spacing_mut().scroll.bar_width = 6.;
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.bg_fill = rgb(0x48494c);
            widgets.hovered.bg_fill = rgb(0x696b70);
            widgets.active.bg_fill = rgb(0x85888e);
            let rates: Vec<u32> = BAUD_RATES.iter().copied().filter(|&r| supported(r)).collect();
            ScrollArea::vertical().id_salt("baud-presets").max_height(262.).show(ui, |ui| {
                for row in rates.chunks(4) {
                    ui.horizontal(|ui| {
                        for &rate in row {
                            if ui
                                .add_sized(
                                    [76., 27.],
                                    Button::selectable(*baud == rate, rate.to_string())
                                        .stroke(Stroke::NONE)
                                        .corner_radius(2),
                                )
                                .clicked()
                            {
                                *baud = rate;
                                draft.clear();
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
}

enum Icon {
    Follow(bool),
    Time(bool),
    Copy,
    Clear,
    Send,
}

impl Icon {
    fn button(self, ui: &mut Ui, preview: bool, enabled: bool) -> bool {
        self.with_hint(ui, preview, enabled, "No output available.")
    }

    fn with_hint(self, ui: &mut Ui, preview: bool, enabled: bool, hint: &str) -> bool {
        let (name, tip, selected) = match self {
            Self::Follow(on) => ("Autoscroll", "Follow new output as it arrives.", Some(on)),
            Self::Time(on) => ("Timestamps", "Show estimated line times at the selected 8N1 baud rate.", Some(on)),
            Self::Copy => ("Copy output", "Copy displayed lines with the current filter and timestamps.", None),
            Self::Send => ("Send", "Send message (Enter).", None),
            Self::Clear => ("Clear output", "Hide output so far. Replay restores retained bytes.", None),
        };
        let response = ui.add_enabled(enabled, |ui: &mut Ui| {
            let (_, rect) = ui.allocate_space(vec2(28., 26.));
            let response = ui.interact(rect, Id::new(("serial", preview, name)), Sense::click());
            response.widget_info(|| match selected {
                Some(on) => WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), on, name),
                None => WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name),
            });
            let p = ui.painter();
            let active = selected == Some(true);
            let style = ui.style().interact(&response);
            if active || response.hovered() || response.has_focus() || response.is_pointer_button_down_on() {
                p.rect(
                    rect,
                    2.,
                    if active { rgb(0x293747) } else { style.weak_bg_fill },
                    BUTTON_BORDER,
                    StrokeKind::Inside,
                );
            }
            if response.has_focus() {
                p.rect_stroke(rect, 2., style.fg_stroke, StrokeKind::Inside);
            }
            let ink = Stroke::new(1.6_f32, if active { ACCENT } else { INK });
            let c = rect.center();
            let at = |x, y| c + vec2(x, y) * 0.92;
            let line = |x, y, u, v| p.line_segment([at(x, y), at(u, v)], ink);
            match self {
                Self::Follow(_) => {
                    for y in [-6.5, 0.] {
                        p.add(Shape::line(vec![at(-7., y), at(0., y + 6.5), at(7., y)], ink));
                    }
                }
                Self::Time(_) => {
                    p.circle_stroke(c, 7., ink);
                    p.add(Shape::line(vec![at(0., -4.5), c, at(3.5, 2.)], ink));
                }
                Self::Copy => {
                    let outline = Stroke::new(1.25_f32, ink.color);
                    p.add(Shape::line(
                        vec![at(-6.5, 5.), at(-6.5, -7.), at(-6., -8.), at(1., -8.), at(2., -7.)],
                        outline,
                    ));
                    p.add(Shape::closed_line(
                        vec![
                            at(-4., -5.5),
                            at(2.5, -5.5),
                            at(6.5, -1.5),
                            at(6.5, 7.),
                            at(5.5, 8.),
                            at(-3., 8.),
                            at(-4., 7.),
                        ],
                        outline,
                    ));
                }
                Self::Send => {
                    let stroke = Stroke::new(1.6_f32, ACCENT);
                    p.add(Shape::closed_line(vec![at(-7., -7.), at(8., 0.), at(-7., 7.), at(-4., 0.)], stroke));
                    p.line_segment([at(-4., 0.), at(2., 0.)], stroke);
                }
                Self::Clear => {
                    line(-7., -5., 7., -5.);
                    line(-2.5, -8., 2.5, -8.);
                    p.add(Shape::line(vec![at(-5.5, -5.), at(-4.5, 7.), at(4.5, 7.), at(5.5, -5.)], ink));
                    for x in [-1.5, 1.5] {
                        line(x, -2., x, 4.);
                    }
                }
            }
            response
        });
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.strong(name);
                ui.label(tip);
            })
            .on_disabled_hover_ui(|ui| {
                ui.strong(name);
                ui.label(hint);
            })
            .clicked()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Options {
    follow: bool,
    timestamps: bool,
    ending: &'static str,
}

impl Default for Options {
    fn default() -> Self {
        Self { follow: true, timestamps: false, ending: "\n" }
    }
}

#[derive(Default)]
pub(super) struct SerialView {
    pub(super) options: Options,
    query: String,
    away_from_tail: bool,
    baud_draft: String,
    message: String,
    // Absolute stream position so cleared bytes stay hidden as the UART tail rotates.
    pub(super) cleared: u64,
}

impl SerialView {
    fn composer(
        &mut self,
        ui: &mut Ui,
        preview: bool,
        unavailable: Option<&str>,
        live: bool,
        send: impl FnOnce(&[u8]) -> bool,
    ) {
        const ENDINGS: [(&str, &str); 4] = [("No ending", ""), ("LF", "\n"), ("CR", "\r"), ("CRLF", "\r\n")];
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let size = vec2((ui.available_width() - 144.).max(60.), 26.);
            let (_, rect) = ui.allocate_space(size);
            let p = ui.painter().clone();
            p.rect_filled(rect, 2., PAPER);
            let edit = pane(ui, rect, "serial-message").add_enabled(
                live,
                TextEdit::singleline(&mut self.message)
                    .id(Id::new(("serial", preview, "Message")))
                    .hint_text(RichText::new(unavailable.unwrap_or("Send a message")).color(MUTED))
                    .char_limit(UART_MESSAGE_LIMIT + 1)
                    .frame(false)
                    .margin(Margin::symmetric(9, 0))
                    .min_size(size)
                    .desired_width(size.x - 18.)
                    .vertical_align(Align::Center),
            );
            let ending = &mut self.options.ending;
            let label = ENDINGS.iter().find(|(_, value)| value == ending).map_or("", |item| item.0);
            ComboBox::from_id_salt("serial-ending")
                .width(104.)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (name, suffix) in ENDINGS {
                        ui.selectable_value(ending, suffix, name);
                    }
                })
                .response
                .on_hover_text("Line ending appended to each message");
            let too_long = self.message.len() + ending.len() > UART_MESSAGE_LIMIT;
            let reason = unavailable.or({
                if too_long {
                    Some("Shorten the message to 255 UTF-8 bytes including the line ending.")
                } else if self.message.is_empty() && ending.is_empty() {
                    Some("Enter a message.")
                } else {
                    None
                }
            });
            let color = if too_long {
                Color32::LIGHT_RED
            } else if edit.has_focus() {
                ACCENT
            } else {
                BORDER
            };
            p.rect_stroke(rect, 2., Stroke::new(1_f32, color), StrokeKind::Inside);
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let clicked = Icon::Send.with_hint(ui, preview, reason.is_none(), reason.unwrap_or_default());
            if (clicked || enter) && live {
                if reason.is_none() && send(format!("{}{}", self.message, ending).as_bytes()) {
                    self.message.clear();
                }
                edit.request_focus();
            }
        });
    }

    fn output(&self, bytes: &[u8], omitted: u64, baud: u32) -> String {
        let skip = self.cleared.saturating_sub(omitted).min(bytes.len() as u64) as usize;
        let query = self.query.to_lowercase();
        let mut out = String::new();
        let mut offset = omitted + skip as u64;
        for raw in bytes[skip..].split_inclusive(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(raw);
            if query.is_empty() || line.to_lowercase().contains(&query) {
                if self.options.timestamps {
                    // 8N1 uses ten bits per byte. No acquisition clock is available.
                    let ms = u128::from(offset) * 10_000 / u128::from(baud);
                    let _ = write!(out, "[~{}.{:03} s] ", ms / 1000, ms % 1000);
                }
                out.push_str(&line);
            }
            offset += raw.len() as u64;
        }
        out
    }
}

impl Monitor {
    pub(super) fn replay_controls(&mut self, ui: &mut Ui) {
        if self.baud == 0 {
            self.baud = 9600;
        }
        #[cfg(target_os = "linux")]
        let (source, physical_active) = match &self.physical {
            Some(p) => (Some(&p.data), p.is_active()),
            None => (None, false),
        };
        #[cfg(not(target_os = "linux"))]
        let (source, physical_active): (Option<&(u64, Vec<u8>)>, bool) = (None, false);
        let stream = source.unwrap_or(&self.uart);
        let omitted = stream.0.saturating_sub(stream.1.len() as u64);
        let omitted = if source.is_some() {
            omitted
        } else {
            omitted + self.result["measurement"]["uart_omitted"].as_u64().unwrap_or(0)
        };
        let has_bytes = !stream.1.is_empty();
        let total = omitted + stream.1.len() as u64;
        #[cfg(target_os = "linux")]
        let physical_status =
            self.physical.as_ref().map(|p| (p.status_label(), p.location.clone(), p.rx_burst, p.tx_error.clone()));
        let busy = self.busy();
        let mut disconnect = false;
        let mut connect = false;
        let prev_baud = self.baud;
        let on_board = matches!(self.destination, super::Destination::Board(_));
        let view = &mut self.serial;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            #[cfg(target_os = "linux")]
            if physical_active {
                if ui.button("Disconnect").on_hover_text("Close the port and release its lock.").clicked() {
                    disconnect = true;
                }
            } else if on_board {
                let (label, tip) = match &self.destination {
                    super::Destination::Board(Some(tty)) => (
                        "Connect",
                        format!("Open /dev/{tty} at the selected baud rate. Sending requires approval."),
                    ),
                    _ => ("Connect…", "Choose a USB port, then open the serial monitor.".to_owned()),
                };
                if ui.button(label).on_hover_text(tip).clicked() {
                    connect = true;
                }
            }
            if !physical_active && !on_board && ui.add_enabled(!busy && has_bytes, Button::new("Replay 8N1")).clicked() {
                view.cleared = 0;
                self.playback = Some(Instant::now());
            }
            baud_picker(ui, &mut self.baud, &mut view.baud_draft, physical_active);
            ui.add(Label::new(RichText::new(format!("{total} bytes · {omitted} omitted")).weak()).truncate());
            #[cfg(target_os = "linux")]
            if let Some(((color, label), location, rx_burst, tx_error)) = physical_status {
                let mut content_w = 8. + 6. + ui.painter().layout_no_wrap(label.clone(), FontId::monospace(12.), color).size().x;
                if rx_burst {
                    content_w += 6. + ui.painter().layout_no_wrap("RX burst".to_owned(), FontId::monospace(11.), rgb(0xdfbf93)).size().x;
                }
                if tx_error.is_some() {
                    content_w += 6. + ui.painter().layout_no_wrap("TX error".to_owned(), FontId::monospace(11.), Color32::LIGHT_RED).size().x;
                }
                let avail_w = ui.available_width();
                let left_pad = ((avail_w - content_w) * 0.5).max(0.);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if left_pad > 0. {
                        ui.add_space(left_pad);
                    }
                    let (dot, _) = ui.allocate_exact_size(vec2(8., 14.), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.2, color);
                    ui.add(Label::new(RichText::new(label).color(color).size(12.)).truncate())
                        .on_hover_text(format!("USB {location}"));
                    if rx_burst {
                        ui.colored_label(rgb(0xdfbf93), RichText::new("RX burst").size(11.))
                            .on_hover_text(
                                "RX exceeded baud rate · buffered or repeated data possible. Check sequence numbers before relying on message counts or timing.",
                            );
                    }
                    if let Some(error) = tx_error {
                        ui.colored_label(Color32::LIGHT_RED, RichText::new("TX error").size(11.))
                            .on_hover_text(format!("TX · {error}"));
                    }
                });
            }
        });
        #[cfg(target_os = "linux")]
        if physical_active
            && self.baud != prev_baud
            && let Some(physical) = &mut self.physical
            && !physical.set_baud(self.baud)
        {
            self.baud = physical.baud;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = prev_baud;
        #[cfg(target_os = "linux")]
        if disconnect {
            self.disconnect_physical();
        }
        #[cfg(target_os = "linux")]
        if connect {
            self.connect_requested = true;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (disconnect, connect);
    }

    pub(super) fn serial(&mut self, ui: &mut Ui, wiring: bool) {
        #[cfg(target_os = "linux")]
        let physical_info = self.physical.as_ref().map(|p| (p.is_active(), p.allow_tx, p.tx_pending));
        #[cfg(target_os = "linux")]
        if physical_info.is_none() && self.result["measurement"]["uart_port"] == "Serial1" {
            ui.label("Serial1 (UART1) output · USB Serial is unavailable.");
        }
        #[cfg(not(target_os = "linux"))]
        if self.result["measurement"]["uart_port"] == "Serial1" {
            ui.label("Serial1 (UART1) output · USB Serial is unavailable.");
        }
        #[cfg(target_os = "linux")]
        let physical_active_banner = physical_info.is_some();
        #[cfg(not(target_os = "linux"))]
        let physical_active_banner = false;
        let live_worker = !physical_active_banner
            && self.worker.as_ref().is_some_and(|w| w.interactive && !w.handle.is_finished());
        if live_worker {
            let board = self.source.as_ref().map(|(_, b)| b.as_str()).unwrap_or_default();
            let mode = esp_uart_mode(board);
            let (dot_color, status_text, hover) = if !self.sample.ready {
                (
                    rgb(0xdfbf93),
                    format!("Starting live simulation · {board}…"),
                    "Compiling and booting firmware in the offline simulator.",
                )
            } else if self.contacts.paused {
                (MUTED, format!("Paused · {board}"), "Simulation paused. Resume to continue UART I/O.")
            } else {
                match mode {
                    Some(EspUartMode::Bidirectional) => (
                        TEAL,
                        format!("Live · {board} · QEMU UART0 RX/TX"),
                        "Bidirectional UART0 connected to Espressif QEMU. Serial.available() and Serial.read() receive messages sent below.",
                    ),
                    Some(EspUartMode::BidirectionalFifoFull) => (
                        TEAL,
                        format!("Live · {board} · QEMU UART0 RX/TX (FIFO-full RX)"),
                        "Bidirectional UART0 connected to Espressif QEMU. On ESP32-C6 QEMU, RX interrupts fire on FIFO full (call Serial.setRxFIFOFull(1) for immediate single-byte reads).",
                    ),
                    Some(EspUartMode::TxOnly) => (
                        rgb(0xdfbf93),
                        format!("Live · {board} · QEMU UART0 TX only"),
                        "Experimental ESP32-S2 prototype streams live UART0 output. UART0 RX input is unavailable.",
                    ),
                    None => {
                        (TEAL, format!("Live · {board} · simavr UART"), "Bidirectional UART connected to simavr.")
                    }
                }
            };
            Frame::NONE
                .fill(rgb(0x1c1e21))
                .stroke(SEP)
                .corner_radius(3)
                .inner_margin(Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(8., 14.), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.2, dot_color);
                        ui.add(Label::new(RichText::new(&status_text).color(dot_color).size(11.5)).truncate())
                            .on_hover_text(hover);
                        if self.live_plain && self.sample.ready {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                if ui.small_button("Stop").clicked() {
                                    self.contacts.stop = true;
                                }
                                if ui.small_button("Restart").clicked() {
                                    self.contacts.restart = true;
                                }
                                if ui.small_button(if self.contacts.paused { "Resume" } else { "Pause" }).clicked()
                                {
                                    self.contacts.paused = !self.contacts.paused;
                                }
                            });
                        }
                    });
                });
            ui.add_space(2.);
        }
        #[cfg(target_os = "linux")]
        let stream = self.physical.as_ref().map_or(&self.uart, |p| &p.data);
        #[cfg(not(target_os = "linux"))]
        let stream = &self.uart;
        let omitted = stream.0.saturating_sub(stream.1.len() as u64);
        let view = &mut self.serial;
        let mut n = stream.1.len();
        if let Some(start) = self.playback {
            n = n.min((start.elapsed().as_secs_f32() * self.baud as f32 / 10.) as usize);
            if n < stream.1.len() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            } else {
                self.playback = None;
            }
        }
        let (resume, output) = ui
            .horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let width = (ui.available_width() - 160.).clamp(150., 248.);
                search_field(
                    ui,
                    ui.make_persistent_id("serial-search"),
                    &mut view.query,
                    "Search output",
                    vec2(width, 26.),
                    ACCENT,
                );
                ui.add_space(4.);
                let toggle = Icon::Follow(view.options.follow).button(ui, self.preview, true);
                view.options.follow ^= toggle;
                let resume = toggle && view.options.follow;
                view.options.timestamps ^= Icon::Time(view.options.timestamps).button(ui, self.preview, true);
                ui.separator();
                let mut output = view.output(&stream.1[..n], omitted, self.baud);
                if Icon::Copy.button(ui, self.preview, !output.is_empty()) {
                    ui.ctx().copy_text(output.clone());
                }
                let end = omitted + n as u64;
                if Icon::Clear.button(ui, self.preview, end > view.cleared) {
                    view.cleared = end;
                    output.clear();
                }
                (resume, output)
            })
            .inner;
        ui.separator();
        let area = ui.available_rect_before_wrap();
        let (lines, composer) = area.split_top_bottom_at_y((area.bottom() - 31.).max(area.top()));
        #[cfg(target_os = "linux")]
        let physical_mode = physical_info;
        #[cfg(not(target_os = "linux"))]
        let physical_mode: Option<(bool, bool, bool)> = None;
        let op = if physical_mode.is_some() {
            None
        } else {
            self.worker.as_ref().filter(|w| w.interactive && !w.handle.is_finished()).map(|w| &w.op)
        };
        let esp_mode = self.source.as_ref().and_then(|(_, board)| esp_uart_mode(board));
        let board_hint = match &self.destination {
            super::Destination::Board(Some(tty)) => Some(format!("Connect to /dev/{tty} to send")),
            super::Destination::Board(None) => Some("Choose a USB port in the toolbar to send".to_owned()),
            super::Destination::Simulator => None,
        };
        let unavailable = if let Some((active, allow_tx, pending)) = physical_mode {
            if !allow_tx {
                Some("Read-only session · enable TX when connecting")
            } else if !active {
                Some("Reconnect to send")
            } else if pending {
                Some("Sending…")
            } else {
                None
            }
        } else {
            match op {
                Some(_) if esp_mode == Some(EspUartMode::TxOnly) => {
                    Some("ESP32-S2 prototype · UART TX only (send unavailable)")
                }
                None if board_hint.is_some() => board_hint.as_deref(),
                None => Some("Start a live simulation (F5) to send"),
                Some(_) if self.contacts.paused => Some("Resume to send"),
                Some(_) if self.contacts.stop || self.contacts.restart => Some("Simulation stopping"),
                Some(op) => match op.uart_status() {
                    UartStatus::Unavailable if esp_mode.is_some() && !self.sample.ready => {
                        Some("Waiting for ESP32 to boot…")
                    }
                    UartStatus::Unavailable if esp_mode.is_some() => Some("UART receiver unavailable"),
                    UartStatus::Unavailable => Some("Waiting for UART · check Serial.begin or update simulator"),
                    UartStatus::Sending => Some("Sending…"),
                    UartStatus::Ready => None,
                },
            }
        };
        let composer_live = physical_mode
            .map_or(op.is_some() && esp_mode != Some(EspUartMode::TxOnly), |(active, allow_tx, _)| {
                active && allow_tx
            });
        #[cfg(target_os = "linux")]
        let physical = self.physical.as_mut();
        #[cfg(not(target_os = "linux"))]
        let physical: Option<&mut ()> = None;
        view.composer(
            &mut pane(ui, composer, "serial-composer"),
            self.preview,
            unavailable,
            composer_live,
            |bytes| {
                #[cfg(target_os = "linux")]
                if let Some(p) = physical {
                    return p.send(bytes);
                }
                #[cfg(not(target_os = "linux"))]
                let _ = physical;
                op.is_some_and(|op| op.send_uart(bytes))
            },
        );
        // The wiring scrollbar uses the panel color for inactive widgets.
        // Keep that style local to the output, away from text inputs.
        let mut lines = pane(ui, lines, "serial-output");
        if wiring {
            scroll_style(&mut lines);
        }
        let row_height = lines.text_style_height(&TextStyle::Monospace);
        let not_connected = physical_mode.is_none() && op.is_none() && board_hint.is_some();
        lines.spacing_mut().item_spacing.y = 0.;
        let rows = output.split_terminator('\n').count().max(1);
        let mut scroll = ScrollArea::both()
            .min_scrolled_height(0.)
            .id_salt("serial-lines")
            .auto_shrink([false, false])
            .stick_to_bottom(view.options.follow);
        // egui normally adjusts the offset after layout. When short lines
        // rotate out faster than a viewport per frame that paints a blank pane.
        if resume || (view.options.follow && !view.away_from_tail) {
            scroll = scroll.vertical_scroll_offset((rows as f32 * row_height - lines.available_height()).max(0.));
        }
        let shown = scroll.show_rows(&mut lines, row_height, rows, |ui, visible| {
            if output.is_empty() {
                ui.weak(if !view.query.is_empty() {
                    "No matching lines"
                } else if view.cleared > omitted {
                    "Output cleared"
                } else if not_connected {
                    "Not connected"
                } else {
                    "No serial output"
                });
            } else {
                for line in output.split_terminator('\n').skip(visible.start).take(visible.len()) {
                    ui.add(Label::new(RichText::new(line).monospace()).extend());
                }
            }
        });
        view.away_from_tail = shown.state.offset.y + shown.inner_rect.height() + 1. < shown.content_size.y;
    }
}

#[test]
fn clear_tracks_the_stream_across_tail_rotation() {
    let mut view = SerialView { cleared: 6, ..Default::default() };
    assert_eq!(view.output(b"abc", 0, 9600), "");
    assert_eq!(view.output(b"cdefnew\r\n", 2, 9600), "new\r\n");
    assert_eq!(view.output(b"new\xff", 9, 9600), "new�");
    view.options.timestamps = true;
    view.query = "µs".into();
    assert_eq!(view.output("abc\r\n10 µS".as_bytes(), 7, 300), "[~0.400 s] 10 µS");
}

#[test]
fn serial_composer_sends_once_and_keeps_rejected_input() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut view = SerialView::default();
    let mut sent = Vec::new();
    let mut frame = |view: &mut SerialView, events, accept| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(620., 31.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                view.composer(ui, false, None, true, |bytes| {
                    sent.push(bytes.to_vec());
                    accept
                });
            });
        });
    };
    frame(&mut view, vec![], true);
    let center = |name: &str| ctx.read_response(Id::new(("serial", false, name))).unwrap().rect.center();
    for event in crate::tests::click_events(center("Message")) {
        frame(&mut view, vec![event], true);
    }
    frame(&mut view, vec![Event::Text("µ".into())], true);
    let enter = Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(&mut view, vec![enter.clone()], true);
    assert!(view.message.is_empty());
    view.options.ending = "\r\n";
    frame(&mut view, vec![Event::Text("next".into())], true);
    for event in crate::tests::click_events(center("Send")) {
        frame(&mut view, vec![event], false);
    }
    assert_eq!(view.message, "next");
    frame(&mut view, vec![enter.clone()], true);
    assert!(view.message.is_empty());
    view.message = "µ".repeat(127);
    frame(&mut view, vec![enter], true);
    assert_eq!(view.message.len(), 254);
    assert_eq!(sent, ["µ\n".as_bytes(), b"next\r\n", b"next\r\n"]);
}

#[test]
fn wiring_monitor_keeps_light_input_colors() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());
    monitor.serial.query = "needle".into();
    monitor.serial.message = "draft".into();
    let output = ctx.run(RawInput::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| monitor.output(ui, false, true));
    });
    for label in ["needle", "draft", "LF"] {
        let text = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        let color = text.override_text_color.unwrap_or(text.fallback_color);
        assert!(color.to_srgba_unmultiplied()[0] > 150, "{label}: {color:?}");
    }
}

#[test]
fn toolbar_fits_minimum_window() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial("test".into());
    monitor.result = json!({"measurement": {}});
    monitor.serial.query = "test".into();
    monitor.playback = None;
    let input =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 197.))), ..Default::default() };
    let output = ctx.run(input, |ctx| {
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| monitor.output(ui, false, false));
    });
    for s in output.shapes {
        if let Shape::Text(t) = s.shape {
            let rect = Rect::from_min_size(t.pos, t.galley.size());
            assert!(s.clip_rect.contains_rect(rect), "{} {rect:?} {:?}", t.galley.text(), s.clip_rect);
        }
    }
}

#[test]
fn autoscroll_pauses_and_resumes() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial("first\n".into());
    monitor.playback = None;
    let frame = |monitor: &mut Monitor, events| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 197.))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| monitor.output(ui, false, false));
        });
        let toggle = ctx.read_response(Id::new(("serial", true, "Autoscroll"))).unwrap().rect.center();
        let visible = |label: &str| {
            output.shapes.iter().any(|s| {
                matches!(&s.shape, Shape::Text(t)
                if t.galley.text() == label && s.clip_rect.intersects(t.galley.rect.translate(t.pos.to_vec2())))
            })
        };
        (toggle, (visible("first"), visible("last")))
    };
    let (toggle, _) = frame(&mut monitor, vec![]);
    for event in crate::tests::click_events(toggle) {
        frame(&mut monitor, vec![event]);
    }
    assert!(!monitor.serial.options.follow);
    monitor.uart.1.extend_from_slice(&b"extra\n".repeat(50));
    monitor.uart.1.extend_from_slice(b"last\n");
    monitor.uart.0 = monitor.uart.1.len() as u64;
    frame(&mut monitor, vec![]);
    assert_eq!(frame(&mut monitor, vec![]).1, (true, false));
    for event in crate::tests::click_events(toggle) {
        frame(&mut monitor, vec![event]);
    }
    assert!(monitor.serial.options.follow);
    for _ in 0..30 {
        frame(&mut monitor, vec![]);
    }
    assert_eq!(frame(&mut monitor, vec![]).1, (false, true));
}

#[test]
#[ignore = "release serial layout and tessellation benchmark"]
fn serial_render_benchmark() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());
    monitor.playback = None;
    let data = (0..9216).map(|i| format!("SF {i:04} {i:0110}\r\n")).collect::<String>();
    for size in [65536, 524288, 1048576] {
        let mut samples = vec![];
        for i in 0..24 {
            let end = size + i * 240;
            monitor.uart = (end as u64, data.as_bytes()[end - size..end].to_vec());
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 400.))),
                events: vec![Event::PointerMoved(pos2(120. + i as f32, 180.))],
                ..Default::default()
            };
            let start = Instant::now();
            let out = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| monitor.serial(ui, false));
            });
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            if i >= 4 {
                samples.push(start.elapsed().as_micros());
            }
        }
        samples.sort_unstable();
        eprintln!("{size} bytes median {} µs p95 {} µs", samples[9], samples[18]);
    }
}

#[test]
#[ignore = "60-second 1 MB/s serial replay benchmark"]
fn serial_replay_1mbps_60s() {
    const RING_LIMIT: usize = 1_048_576;
    const TARGET_BYTES: u64 = 60_000_000;
    const DURATION_SECS: u64 = 60;
    const FPS: u64 = 60;
    const TOTAL_FRAMES: u64 = DURATION_SECS * FPS;

    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());
    monitor.playback = None;

    let mut ring: Vec<u8> = Vec::with_capacity(RING_LIMIT);
    let mut total: u64 = 0;
    let mut seq: u64 = 0;
    let mut frame_us: Vec<u128> = Vec::with_capacity(TOTAL_FRAMES as usize);
    let mut saw_omitted_label = false;

    let start = Instant::now();
    for frame in 1..=TOTAL_FRAMES {
        let target = TARGET_BYTES * frame / TOTAL_FRAMES;
        let mut chunk = Vec::with_capacity((target - total) as usize + 128);
        while total + chunk.len() as u64 + 120 <= target {
            use std::io::Write;
            let _ = write!(&mut chunk, "SF {seq:08} {:0106}\r\n", seq);
            seq += 1;
        }
        if total + (chunk.len() as u64) < target {
            let rem = (target - total - chunk.len() as u64) as usize;
            chunk.extend(std::iter::repeat_n(b'X', rem));
        }
        total += chunk.len() as u64;
        if chunk.len() >= RING_LIMIT {
            ring.clear();
            ring.extend_from_slice(&chunk[chunk.len() - RING_LIMIT..]);
        } else {
            let overflow = (ring.len() + chunk.len()).saturating_sub(RING_LIMIT);
            if overflow > 0 {
                ring.drain(..overflow);
            }
            ring.extend_from_slice(&chunk);
        }
        monitor.uart = (total, ring.clone());

        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 400.))),
            ..Default::default()
        };
        let t0 = Instant::now();
        let out = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                monitor.replay_controls(ui);
                monitor.serial(ui, false);
            });
        });
        let omitted = total.saturating_sub(ring.len() as u64);
        if frame == TOTAL_FRAMES {
            let expected = format!("{total} bytes · {omitted} omitted");
            saw_omitted_label = out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, epaint::Shape::Text(t) if t.galley.text().contains(&expected)));
        }
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        frame_us.push(t0.elapsed().as_micros());

        if frame % (10 * FPS) == 0 || frame == 5 * FPS {
            #[cfg(target_os = "linux")]
            if let Ok(text) = std::fs::read_to_string("/proc/self/smaps_rollup") {
                let mut rss = 0u64;
                let mut priv_dirty = 0u64;
                for line in text.lines() {
                    if let Some(v) = line.strip_prefix("Rss:") {
                        rss = v.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    } else if let Some(v) = line.strip_prefix("Private_Dirty:") {
                        priv_dirty = v.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    }
                }
                eprintln!(
                    "t={:2}s total={total} retained={} omitted={omitted} rss={rss} KiB priv={priv_dirty} KiB",
                    frame / FPS,
                    ring.len()
                );
            }
        }

        let due = Duration::from_nanos(frame * 1_000_000_000 / FPS);
        if let Some(rem) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(rem);
        }
    }

    let elapsed = start.elapsed().as_secs_f64();
    assert_eq!(total, TARGET_BYTES);
    assert_eq!(ring.len(), RING_LIMIT);
    assert!(saw_omitted_label, "expected visible omitted count label in final frame");
    frame_us.sort_unstable();
    let median = frame_us[frame_us.len() / 2];
    let p95 = frame_us[(frame_us.len() * 95) / 100];
    let max = *frame_us.last().unwrap();
    eprintln!(
        "DONE elapsed={elapsed:.2}s total={total} retained={} omitted={} frame_median={median}us p95={p95}us max={max}us",
        ring.len(),
        total - ring.len() as u64
    );
}

#[test]
fn following_tail_stays_visible_when_short_records_roll_out() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());
    monitor.playback = None;
    for count in [1000, 1000, 1000, 500, 300, 200] {
        let data = format!("{}latest-{count}\r\n", "old\r\n".repeat(count));
        monitor.uart = (10000, data.into_bytes());
        let out = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 400.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| monitor.serial(ui, false));
            },
        );
        if count < 1000 {
            assert!(
                out.shapes.iter().any(|s| matches!(&s.shape, epaint::Shape::Text(t)
                if t.galley.text().contains(&format!("latest-{count}")) &&
                s.clip_rect.intersects(t.galley.rect.translate(t.pos.to_vec2())))),
                "tail missing at {count}"
            );
        }
    }
}
