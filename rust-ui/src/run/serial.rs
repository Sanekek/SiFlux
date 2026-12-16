use super::*;
use std::fmt::Write;

const ACCENT: Color32 = rgb(0xabc7e6);

const BAUD_RATES: &[u32] = &[
    50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 14400, 19200, 28800, 31250, 38400, 56000,
    57600, 74880, 115200, 128000, 153600, 230400, 250000, 256000, 460800, 500000, 576000, 921600, 1000000,
    1500000, 2000000, 3000000, 4000000,
];

fn baud_picker(ui: &mut Ui, baud: &mut u32, draft: &mut String) {
    ComboBox::from_id_salt("serial-baud")
        .width(154.)
        .height(360.)
        .selected_text(format!("{baud} baud"))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.set_min_width(322.);
            ui.horizontal(|ui| {
                let field = ui
                    .add(TextEdit::singleline(draft).hint_text("Custom baud").desired_width(210.).char_limit(32));
                let rate = draft.trim().parse::<std::num::NonZeroU32>().ok();
                let apply = ui.add_enabled(rate.is_some(), Button::new("Apply")).clicked();
                if let Some(rate) = rate {
                    if apply || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                        *baud = rate.get();
                        draft.clear();
                        ui.close();
                    }
                } else if !draft.is_empty() {
                    field.on_hover_text("Enter a whole number from 1 to 4,294,967,295");
                    ui.colored_label(Color32::LIGHT_RED, "!");
                }
            });
            ui.separator();
            for row in BAUD_RATES.chunks(4) {
                ui.horizontal(|ui| {
                    for &rate in row {
                        if ui.add_sized([76., 27.], Button::selectable(*baud == rate, rate.to_string())).clicked()
                        {
                            *baud = rate;
                            draft.clear();
                            ui.close();
                        }
                    }
                });
            }
        });
}

fn search_field(ui: &mut Ui, query: &mut String) {
    let width = (ui.available_width() - 160.).clamp(150., 248.);
    let (_, rect) = ui.allocate_space(vec2(width, 26.));
    let p = ui.painter().clone();
    p.rect_filled(rect, 6., PAPER);
    let mut field = rect;
    let mut cleared = false;
    if !query.is_empty() {
        let (input, clear) = rect.split_left_right_at_x(rect.right() - 26.);
        field = input;
        let button = ui.interact(clear, ui.id().with("clear-search"), Sense::click());
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Clear search"));
        if button.hovered() || button.has_focus() {
            p.circle_filled(clear.center(), 9., BORDER);
        }
        text(&p, clear.center(), Align2::CENTER_CENTER, "×", 15., INK);
        if button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Clear search").clicked() {
            query.clear();
            cleared = true;
        }
    }
    let edit = pane(ui, field, "serial-search").add(
        TextEdit::singleline(query)
            .hint_text(RichText::new("Search output").color(MUTED))
            .char_limit(256)
            .frame(false)
            .margin(Margin { left: 28, right: 5, top: 0, bottom: 0 })
            .min_size(field.size())
            .desired_width(field.width() - 33.)
            .vertical_align(Align::Center),
    );
    if cleared {
        edit.request_focus();
    }
    let accent = if edit.has_focus() { ACCENT } else { MUTED };
    let border = if edit.has_focus() {
        ACCENT
    } else if edit.hovered() {
        MUTED
    } else {
        BORDER
    };
    p.rect_stroke(rect, 6., Stroke::new(1_f32, border), StrokeKind::Inside);
    let center = rect.left_center() + vec2(12., -1.);
    let stroke = Stroke::new(1.5_f32, accent);
    p.circle_stroke(center, 4.5, stroke);
    p.line_segment([center + vec2(3., 3.), center + vec2(7., 7.)], stroke);
}

enum Icon {
    Follow(bool),
    Time(bool),
    Copy,
    Clear,
}

impl Icon {
    fn button(self, ui: &mut Ui, preview: bool, enabled: bool) -> bool {
        let (name, tip, selected) = match self {
            Self::Follow(on) => ("Autoscroll", "Follow new output as it arrives.", Some(on)),
            Self::Time(on) => ("Timestamps", "Show estimated line times at the selected 8N1 baud rate.", Some(on)),
            Self::Copy => ("Copy output", "Copy displayed lines with the current filter and timestamps.", None),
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
                p.rect_filled(rect, 4., if active { rgb(0x293747) } else { style.weak_bg_fill });
            }
            if response.has_focus() {
                p.rect_stroke(rect, 4., style.fg_stroke, StrokeKind::Inside);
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
                ui.label("No output available.");
            })
            .clicked()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Options {
    follow: bool,
    timestamps: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { follow: true, timestamps: false }
    }
}

#[derive(Default)]
pub(super) struct SerialView {
    pub(super) options: Options,
    query: String,
    baud_draft: String,
    // Absolute stream position so cleared bytes stay hidden as the UART tail rotates.
    cleared: u64,
}

impl SerialView {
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
        let omitted = self.uart.0.saturating_sub(self.uart.1.len() as u64);
        let busy = self.busy();
        let view = &mut self.serial;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled(!busy && !self.uart.1.is_empty(), Button::new("Replay 8N1")).clicked() {
                view.cleared = 0;
                self.playback = Some(Instant::now());
            }
            baud_picker(ui, &mut self.baud, &mut view.baud_draft);
            ui.add(
                Label::new(RichText::new(format!("{} bytes · {omitted} omitted", self.uart.0)).weak()).truncate(),
            );
        });
    }

    pub(super) fn serial(&mut self, ui: &mut Ui) {
        let omitted = self.uart.0.saturating_sub(self.uart.1.len() as u64);
        let view = &mut self.serial;
        let mut n = self.uart.1.len();
        if let Some(start) = self.playback {
            n = n.min((start.elapsed().as_secs_f32() * self.baud as f32 / 10.) as usize);
            if n < self.uart.1.len() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            } else {
                self.playback = None;
            }
        }
        let (resume, output) = ui
            .horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                search_field(ui, &mut view.query);
                ui.add_space(4.);
                let toggle = Icon::Follow(view.options.follow).button(ui, self.preview, true);
                view.options.follow ^= toggle;
                let resume = toggle && view.options.follow;
                view.options.timestamps ^= Icon::Time(view.options.timestamps).button(ui, self.preview, true);
                ui.separator();
                let mut output = view.output(&self.uart.1[..n], omitted, self.baud);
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
        ScrollArea::both()
            .id_salt("serial-lines")
            .auto_shrink([false, false])
            .stick_to_bottom(view.options.follow)
            .show(ui, |ui| {
                if output.is_empty() {
                    ui.weak(if !view.query.is_empty() {
                        "No matching lines"
                    } else if view.cleared > omitted {
                        "Output cleared"
                    } else {
                        "No serial output"
                    });
                } else {
                    ui.add(
                        Label::new(RichText::new(output.strip_suffix('\n').unwrap_or(&output)).monospace())
                            .extend(),
                    );
                }
                if resume {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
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
        let mut top = 0.;
        for s in output.shapes {
            if let Shape::Text(t) = s.shape
                && t.galley.text().starts_with("first")
            {
                top = t.pos.y;
            }
        }
        (toggle, top)
    };
    let (toggle, _) = frame(&mut monitor, vec![]);
    for event in crate::tests::click_events(toggle) {
        frame(&mut monitor, vec![event]);
    }
    assert!(!monitor.serial.options.follow);
    monitor.uart.1.extend_from_slice(&b"extra\n".repeat(50));
    monitor.uart.0 = monitor.uart.1.len() as u64;
    frame(&mut monitor, vec![]);
    assert!(frame(&mut monitor, vec![]).1 > 0.);
    for event in crate::tests::click_events(toggle) {
        frame(&mut monitor, vec![event]);
    }
    assert!(monitor.serial.options.follow);
    for _ in 0..30 {
        frame(&mut monitor, vec![]);
    }
    assert!(frame(&mut monitor, vec![]).1 < -500.);
}
