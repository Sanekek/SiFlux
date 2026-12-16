use super::*;
use std::fmt::Write;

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
            ComboBox::from_id_salt("serial-baud")
                .width(118.)
                .selected_text(format!("{} baud", self.baud))
                .show_ui(ui, |ui| {
                    for baud in [300, 9600, 115200] {
                        ui.selectable_value(&mut self.baud, baud, format!("{baud} baud"));
                    }
                });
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
            }
        }
        let (resume, output) = ui
            .horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut view.query)
                        .hint_text("Search output")
                        .char_limit(256)
                        .desired_width((ui.available_width() - 440.).clamp(120., 240.)),
                );
                if ui.add_enabled(!view.query.is_empty(), Button::new("×")).on_hover_text("Clear search").clicked()
                {
                    view.query.clear();
                }
                let resume = ui.checkbox(&mut view.options.follow, "Autoscroll").changed() && view.options.follow;
                ui.checkbox(&mut view.options.timestamps, "Timestamps").on_hover_text(
                    "Estimated line start at the selected 8N1 baud rate, in seconds from byte zero.",
                );
                ui.separator();
                let mut output = view.output(&self.uart.1[..n], omitted, self.baud);
                if ui
                    .add_enabled(!output.is_empty(), Button::new("Copy output"))
                    .on_hover_text("Copy all displayed lines, including timestamps if enabled")
                    .clicked()
                {
                    ui.ctx().copy_text(output.clone());
                }
                let end = omitted + n as u64;
                if ui
                    .add_enabled(end > view.cleared, Button::new("Clear output"))
                    .on_hover_text("Hide output so far. Replay restores retained bytes.")
                    .clicked()
                {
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
        let mut toggle = Pos2::ZERO;
        let mut top = 0.;
        for s in output.shapes {
            if let Shape::Text(t) = s.shape {
                if t.galley.text() == "Autoscroll" {
                    toggle = t.pos + t.galley.size() * 0.5;
                } else if t.galley.text().starts_with("first") {
                    top = t.pos.y;
                }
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
