use crate::{Result, canvas::TEAL, project::Project, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::{Operation, measurement};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Worker {
    op: Arc<Operation>,
    probing: bool,
    handle: JoinHandle<Value>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.op.cancel();
            let _ = worker.handle.join();
        }
    }
}
#[derive(Default)]
pub struct Contacts {
    pub paused: bool,
    pub restart: bool,
    closed: u16,
    held: u16,
    pub stop: bool,
}
impl Contacts {
    pub fn press(&mut self, input: &Value, shift: bool) {
        if let Some(pin @ 2..=13) = input["pin"].as_u64() {
            let mask = 1 << pin;
            if shift || input["toggle"] == true {
                self.closed ^= mask
            } else {
                self.held = mask;
                self.closed |= mask
            }
        }
    }
    pub fn release(&mut self) {
        self.closed &= !self.held;
        self.held = 0;
    }
    fn command(&self) -> u16 {
        if self.stop || self.restart {
            1
        } else {
            self.closed | ((self.paused as u16) << 1)
        }
    }
}
#[derive(Default)]
pub struct Monitor {
    pub contacts: Contacts,
    worker: Option<Worker>,
    pub sample: u32,
    pub result: Value,
    pub data: String,
    pub show: bool,
    pub tab: usize,
    pub source: Option<(Project, String)>,
    uart: (u64, Vec<u8>),
    playback: Option<Instant>,
    pub baud: u32,
    pub zoom: bool,
    preview: bool,
}
impl Monitor {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn start(
        &mut self,
        bytes: Vec<u8>,
        project: Project,
        board: String,
        ctx: Context,
    ) -> Result<()> {
        if self.busy() {
            return Err("An operation is already active".into());
        }
        let probing = serde_json::from_slice::<Value>(&bytes)?["probe"].is_number();
        let op = Arc::new(Operation::default());
        let task = op.clone();
        let handle = thread::Builder::new()
            .name("siflux-build".into())
            .spawn(move || {
                let result = match crate::setup::tools() {
                    Ok(path) => task.run_with_tools(&bytes, Some(&path)),
                    Err(e) => json!({"error":e.to_string()}),
                };
                ctx.request_repaint();
                result
            })?;
        *self = Self {
            worker: Some(Worker {
                op,
                handle,
                probing,
            }),
            contacts: Contacts::default(),
            source: Some((project, board)),
            show: true,
            data: "Running approved snapshot…".into(),
            sample: 0,
            result: Value::Null,
            tab: 0,
            uart: Default::default(),
            playback: None,
            baud: self.baud,
            zoom: self.zoom,
            preview: false,
        };
        Ok(())
    }
    pub fn cancel(&self) {
        if let Some(worker) = &self.worker {
            worker.op.cancel()
        }
    }
    pub fn replay(&mut self, slow: bool) -> Result<()> {
        if self.busy() {
            return Err("Stop the active operation first".into());
        }
        let (trace, bytes): (&[u8], &[u8]) = if slow {
            (
                include_bytes!("../../evidence/m1a/simavr/1hz/trace.json"),
                include_bytes!("../../evidence/m1a/simavr/1hz/uart.bin"),
            )
        } else {
            (
                include_bytes!("../../evidence/m1a/simavr/2hz/trace.json"),
                &[],
            )
        };
        let m = measurement(
            &serde_json::from_slice(trace)?,
            bytes,
            "Replay · simavr 1.7",
        );
        *self = Self::default();
        self.finish(json!({"measurement":m}));
        Ok(())
    }
    fn finish(&mut self, mut value: Value) {
        self.sample = 0;
        self.show = true;
        if value["measurement"].is_object() {
            self.tab = 1;
        }
        let uart = if value["probe"].is_object() {
            &value["probe"]["uart"]
        } else {
            &value["measurement"]["uart"]
        };
        if let Some(bytes) = uart.as_array() {
            self.uart.1 = bytes
                .iter()
                .filter_map(|v| v.as_u64().map(|n| n as u8))
                .collect();
            self.uart.0 = value["probe"]["uart_total"]
                .as_u64()
                .unwrap_or(bytes.len() as u64);
        }
        if let Some(m) = value.as_object_mut() {
            m.remove("build_args");
        }
        self.data = if let Some(e) = value["error"].as_str() {
            format!("{e}\n{}", value["log"].as_str().unwrap_or_default())
        } else {
            format!("{value:#}")
        };
        self.result = value;
    }
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(w) = &self.worker {
            if ctx.input(|i| !i.pointer.primary_down() || !i.focused) {
                self.contacts.release();
            }
            if !w.probing {
                self.sample = w.op.panel(self.contacts.command());
            }
            if let Some(data) = w.op.uart(self.uart.0) {
                self.uart = data
            }
            if w.handle.is_finished() {
                if let Some(done) = self.worker.take() {
                    self.finish(
                        done.handle
                            .join()
                            .unwrap_or_else(|_| json!({"error":"Build worker panicked"})),
                    )
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
    }
    pub fn diagnostic(&self, p: &Project) -> Option<(String, usize)> {
        self.data
            .lines()
            .filter(|s| s.contains("error:"))
            .find_map(|s| {
                let mut loc = s.split_once("<sketch>/")?.1.split(':');
                let name = match loc.next()? {
                    "blink.ino" => p.main(),
                    f => f.to_owned(),
                };
                let line = loc.next()?.parse().ok()?;
                p.files.contains_key(&name).then_some((name, line))
            })
    }
    pub fn initial(wiring: bool) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.baud = 9600;
        out.data=if wiring{"Drag a part from the library. Click two pins to wire them. Esc cancels.\nShow code edits firmware. F5 runs grounded contacts and resistor-fed LEDs on supported plans."}else{"Ctrl+B   Compile for the selected board.\nF5       Uno only · Check D13 over four virtual seconds."}.into();
        out
    }
    pub fn preview_serial(text: String) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.tab = 2;
        out.baud = 115200;
        out.uart = (text.len() as u64, text.into_bytes());
        out.playback = Some(Instant::now());
        out.data = "Dev preview · sample serial stream".into();
        out.preview = true;
        out
    }
    pub fn preview_build(log: String) -> Self {
        let mut out = Self::default();
        out.show = true;
        out.tab = 0;
        out.data = log;
        out.result = json!({"error": "Build failed"});
        out.preview = true;
        out
    }
    pub fn inspector(&mut self, ui: &mut Ui, stale: bool) {
        if stale {
            ui.label("Previous snapshot");
        }
        trace(ui, &self.result["measurement"], &mut self.zoom);
    }
    pub fn output(&mut self, ui: &mut Ui, stale: bool, wiring: bool) {
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect();
        let area = ui.max_rect();
        ui.painter().rect_filled(
            Rect::from_min_size(area.min, vec2(area.width(), 2.)),
            0.,
            BORDER,
        );
        let mut inner = pane(
            ui,
            Rect::from_min_max(area.min + vec2(0., 2.), area.max),
            "console",
        );
        let ui = &mut inner;
        if tab(ui, 0., "Build output", 129., self.tab == 0).clicked() {
            self.tab = 0;
        }
        if tab(ui, 129., "Serial monitor", 145., self.tab == 2).clicked() {
            self.tab = 2;
        }
        if self.result["measurement"].is_object()
            && tab(ui, 274., "D13 trace", 107., self.tab == 1).clicked()
        {
            self.tab = 1;
        }
        let rect = Rect::from_min_max(r.min + vec2(0., 41.), r.max);
        ui.painter().rect_filled(rect, 0., rgb(0x161719));
        let mut body = pane(ui, rect.shrink(16.), "output-body");
        if wiring {
            scroll_style(&mut body);
        }
        let ui = &mut body;
        if stale {
            ui.colored_label(Color32::YELLOW, "Previous snapshot");
        }
        if self.result["error"].is_string() {
            ui.colored_label(
                Color32::LIGHT_RED,
                if self.preview {
                    "Failed · sample diagnostics"
                } else {
                    "Failed · F8 diagnostic"
                },
            );
        }
        match self.tab {
            1 => trace(ui, &self.result["measurement"], &mut self.zoom),
            2 => self.serial(ui),
            _ => {
                let mut area = ScrollArea::both();
                if wiring {
                    area = area
                        .scroll_bar_rect(ui.available_rect_before_wrap().shrink2(vec2(14., 0.)));
                }
                let scroll = area.auto_shrink([false, false]).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(&self.data).color(rgb(0xc3c5c9))).extend());
                });
                if wiring {
                    scroll_ends(ui, scroll, false);
                }
            }
        }
    }
    fn serial(&mut self, ui: &mut Ui) {
        if self.baud == 0 {
            self.baud = 9600
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} bytes · {} omitted",
                self.uart.0,
                self.uart.0.saturating_sub(self.uart.1.len() as u64)
            ));
            for baud in [300, 9600, 115200] {
                ui.selectable_value(&mut self.baud, baud, baud.to_string());
            }
            if ui
                .add_enabled(!self.busy(), Button::new("Replay 8N1"))
                .clicked()
            {
                self.playback = Some(Instant::now());
            }
        });
        let mut n = self.uart.1.len();
        if let Some(start) = self.playback {
            n = n.min((start.elapsed().as_secs_f32() * self.baud as f32 / 10.) as usize);
            if n < self.uart.1.len() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
        }
        ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            ui.monospace(String::from_utf8_lossy(&self.uart.1[..n]));
        });
    }
}
fn trace(ui: &mut Ui, m: &Value, zoom: &mut bool) {
    let Some(events) = m["events"].as_array() else {
        ui.weak("Run an Uno check or replay a saved trace.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("D13  ·  {}  ·  {}", m["verdict"], m["reason"]));
        ui.label(format!(
            "{}  ·  {} events omitted  ·  truncated {}",
            m["backend"], m["omitted"], m["truncated"]
        ));
        ui.checkbox(zoom, "Measured interval");
    });
    let interval = &m["measured"];
    ui.label(format!(
        "Period {} cycles   High {} cycles   First violation {}   Clock {} Hz",
        interval["period_cycles"],
        interval["high_cycles"],
        m["first_violation_cycle"],
        m["clock_hz"]
    ));
    let (r, p) = ui.allocate_painter(
        vec2(ui.available_width(), ui.available_height().clamp(36., 128.)),
        Sense::hover(),
    );
    let first = events
        .first()
        .and_then(|e| e["cycle"].as_u64())
        .unwrap_or_default();
    let last = if m["omitted"] == 0 {
        m["end_exclusive"].as_u64()
    } else {
        events.last().and_then(|e| e["cycle"].as_u64())
    }
    .unwrap_or_default();
    let (lo, hi) = if *zoom {
        (
            interval["rise"].as_u64().unwrap_or(first),
            interval["next_rise"].as_u64().unwrap_or(last),
        )
    } else {
        (first, last)
    };
    let x = |v: u64| {
        r.rect.left()
            + r.rect.width() * (v as f32 - lo as f32) / (hi.saturating_sub(lo).max(1) as f32)
    };
    let mut prev = None;
    for e in events {
        let Some(c) = e["cycle"].as_u64() else {
            continue;
        };
        let pt = pos2(
            x(c),
            if e["high"] == true {
                r.rect.top() + 7.
            } else {
                r.rect.bottom() - 7.
            },
        );
        if let Some(old) = prev {
            p.add(Shape::line(
                vec![old, pos2(pt.x, old.y), pt],
                Stroke::new(2_f32, TEAL),
            ));
        }
        prev = Some(pt);
    }
    if let Some(end) = prev {
        p.line_segment([end, pos2(x(last), end.y)], Stroke::new(2_f32, TEAL));
    }
    if let Some(c) = m["first_violation_cycle"].as_u64() {
        p.vline(
            x(c),
            r.rect.y_range(),
            Stroke::new(2_f32, Color32::LIGHT_RED),
        );
    }
    r.on_hover_ui(|ui| {
        if let Some(pt) = ui.input(|i| i.pointer.hover_pos()) {
            ui.label(format!(
                "Cycle {}",
                lo + ((pt.x - p.clip_rect().left()) / p.clip_rect().width()
                    * hi.saturating_sub(lo) as f32) as u64
            ));
        }
    });
}

#[test]
fn simulated_contact_commands() {
    let mut contacts = Contacts::default();
    let momentary = json!({"pin":2,"toggle":false});
    let toggle = json!({"pin":3,"toggle":true});
    contacts.press(&toggle, false);
    contacts.press(&momentary, false);
    assert_eq!(contacts.command(), 12);
    contacts.release();
    assert_eq!(contacts.command(), 8);
    contacts.press(&momentary, true);
    contacts.release();
    contacts.paused = true;
    assert_eq!(contacts.command(), 14);
    contacts.press(&toggle, false);
    contacts.press(&momentary, true);
    assert_eq!(contacts.command(), 2);
    contacts.restart = true;
    assert_eq!(contacts.command(), 1);
}
