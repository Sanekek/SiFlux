//! Dev-only visual scenarios. Everything here is sample data: opening a
//! preview never reads a project, starts a tool or touches a device.
use crate::{App, Dialog, Project, Result, canvas, run::Monitor, theme::*};
use eframe::egui::*;
use embedded_lab::desktop::{
    Sample,
    capture::{Capture, Channel, Point, Signal},
};
use serde_json::json;

#[derive(Clone, Copy)]
pub struct Scenario {
    pub title: &'static str,
    build: fn() -> Result<Content>,
}

pub const SCENARIOS: &[Scenario] = &[
    Scenario { title: "Circuit diff", build: || Ok(Content::Review(circuit_diff()?)) },
    Scenario {
        title: "Serial burst",
        build: || Ok(Content::Monitor(Box::new(Monitor::preview_serial(serial_text())))),
    },
    Scenario {
        title: "Serial plot",
        build: || Ok(Content::Monitor(Box::new(Monitor::preview_plot(plot_lines())))),
    },
    Scenario {
        title: "Logic analyzer",
        build: || Ok(Content::Monitor(Box::new(Monitor::preview_signals(light_game())))),
    },
    Scenario {
        title: "Build failure",
        build: || Ok(Content::Monitor(Box::new(Monitor::preview_build(build_log())))),
    },
    Scenario {
        title: "D13 trace",
        build: || {
            let mut monitor = Monitor::default();
            monitor.replay(false)?;
            Ok(Content::Monitor(Box::new(monitor)))
        },
    },
    Scenario { title: "Chat reply", build: || Ok(Content::Chat) },
    Scenario { title: "Source diff", build: || Ok(Content::SourceDiff) },
];

enum Content {
    Review(Box<canvas::Review>),
    Monitor(Box<Monitor>),
    Chat,
    SourceDiff,
}

pub struct Preview {
    title: &'static str,
    content: Content,
}

impl Preview {
    /// Returns false when the preview asks to close.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let r = ui.max_rect();
        text(
            ui.painter(),
            r.left_top() + vec2(2., 8.),
            Align2::LEFT_TOP,
            &format!("Dev preview · {}", self.title),
            14.,
            INK,
        );
        text(
            ui.painter(),
            r.left_top() + vec2(2., 22.),
            Align2::LEFT_TOP,
            "Sample data · nothing is applied, saved, built or sent",
            11.5,
            MUTED,
        );
        let close = Rect::from_min_size(r.right_top() + vec2(-68., 4.), vec2(64., 27.));
        if flat(ui, close, "Close", false).clicked() {
            return false;
        }
        let content = Rect::from_min_max(r.min + vec2(0., 40.), r.max);
        match &mut self.content {
            Content::Review(review) => {
                return review.show_read_only(ui, content, self.title);
            }
            Content::Monitor(monitor) => {
                let mut body = pane(ui, content, "dev-preview-monitor");
                monitor.output(&mut body, false, false);
            }
            Content::Chat => {
                let mut body = pane(ui, content, "dev-preview-chat");
                ScrollArea::vertical().show(&mut body, |ui| {
                    ui.heading("Codex conversation");
                    ui.add_space(8.);
                    for &(role, body) in CHAT {
                        chat_message(ui, role, body);
                    }
                    ui.add_space(8.);
                    ui.label("Applied to editor · unsaved");
                });
            }
            Content::SourceDiff => {
                let mut body = pane(ui, content, "dev-preview-diff");
                body.heading("Proposed sketch change");
                body.add_space(8.);
                ScrollArea::both().show(&mut body, |ui| {
                    show_diff(ui, SOURCE_DIFF);
                });
            }
        }
        true
    }
}

impl App {
    pub fn open_preview(&mut self, scenario: Scenario) {
        match (scenario.build)() {
            Ok(content) => {
                self.dialog = Some(Dialog::Preview(Box::new(Preview { title: scenario.title, content })))
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
}

fn circuit_diff() -> Result<Box<canvas::Review>> {
    let before = Project::new("RGB");
    let reply = json!({
        "summary": "Reconnect green to D11, raise its resistor, remove the pull-up and add amber on D6",
        "files": [], "action": "none", "contact": 0,
        "parts": [
            {"id":"r2", "kind":"Resistor", "x":430, "y":160, "rotation":0, "value":"470"},
            {"id":"green", "kind":"LED", "x":630, "y":170, "rotation":0, "value":""},
            {"id":"r4", "kind":"Resistor", "x":520, "y":360, "rotation":0, "value":""},
            {"id":"amber", "kind":"LED", "x":630, "y":360, "rotation":0, "value":"amber"}
        ],
        "remove": ["pull"],
        "disconnect": [{"a":"r2.2","b":"uno.D12"}],
        "connect": [
            {"a":"r2.2","b":"uno.D11"}, {"a":"uno.D6","b":"r4.1"},
            {"a":"r4.2","b":"amber.A"}, {"a":"amber.K","b":"uno.GND"}
        ]
    });
    let (after, edit) = before.review(&reply.to_string(), true)?;
    Ok(canvas::Review::new(&before, &after, edit.diff)?.preview())
}

/// A room whose heater follows a target, 50 times per second.
fn plot_lines() -> impl Iterator<Item = (f64, String)> {
    let (mut temp, mut heating, mut seed) = (22., false, 7u64);
    let mut noise = move |size: f64| {
        seed = seed * 16807 % 2147483647;
        (seed as f64 / 2147483647. - 0.5) * size
    };
    (0..3750).flat_map(move |i| {
        let at = f64::from(i) / 50.;
        let target = [22., 25., 23.5][(at / 14.) as usize % 3];
        let before = heating;
        heating = if heating { temp <= target + 0.35 } else { temp < target - 0.35 };
        temp += (if heating { 27.5 } else { 20. } - temp) * 0.0032;
        let note = (heating != before).then(|| format!("heater {}", if heating { "on" } else { "off" }));
        let outside = 20.6 + 0.5 * (at / 17.).sin() + noise(0.05);
        let line = format!("temp:{:.2},target:{target:.1},outside:{outside:.2}", temp + noise(0.08));
        note.into_iter().chain([line]).map(move |line| (at, line))
    })
}

/// Four lights take turns until the right button is pressed.
fn light_game() -> Capture {
    const HZ: u64 = 16_000_000;
    // Pin, milliseconds and whether that turned it on.
    let mut edges = vec![];
    let mut pulse = |pin: u8, at: u64, length: u64| edges.extend([(at, pin, true), (at + length, pin, false)]);
    for (start, end, button) in [(400, 56_250, 6), (65_300, 80_900, 7)] {
        for (n, at) in (start..end).step_by(217).enumerate() {
            pulse(2 + n as u8 % 4, at, 205);
        }
        pulse(button, end + 130, 162);
        (2..6).for_each(|led| pulse(led, end + 1_270, 480));
    }
    edges.sort_unstable();
    let channel = |name: &str, n: u8, pin: u8, signal: fn(u8) -> Signal| Channel {
        pin: format!("D{pin}"),
        part: format!("{name}{n}"),
        signal: signal(pin),
    };
    let buttons = (0..4).map(|n| channel("sw", n + 1, 6 + n, Signal::Input));
    let leds = (0..4).map(|n| channel("led", n + 1, 2 + n, Signal::Output));
    // The buttons pull their pins down.
    let mut sample = Sample { ready: true, levels: 0x3c0, outputs: 0x3c, adc_mv: None };
    let mut points = vec![Point { tick: 0, sample, gap: false }];
    for (at, pin, _) in edges {
        sample.levels ^= 1 << pin;
        let tick = at * HZ / 1_000;
        // One light goes on when the one before goes off.
        points.pop_if(|point| point.tick == tick);
        points.push(Point { tick, sample, gap: false });
    }
    points.push(Point { tick: 86_950 * HZ / 1_000, sample, gap: false });
    Capture { channels: buttons.chain(leds).collect(), backend: "Sample".into(), hz: HZ, host: false, points }
}

fn build_log() -> String {
    "\
Arduino: 1.8.19 (Linux), Board: \"Arduino Uno\"

<sketch>/Blink.ino: In function 'void loop()':
<sketch>/Blink.ino:12:3: error: 'D12' was not declared in this scope
   12 |   digitalWrite(D12, HIGH);
      |                ^~~
<sketch>/Blink.ino:13:3: error: expected ';' before 'delay'
   13 |   delay(500)
      |   ^~~~~
<sketch>/Blink.ino:18:7: warning: unused variable 'last' [-Wunused-variable]
   18 |   auto last = millis();
      |        ^~~~

exit status 1
Error compiling for board Arduino Uno.
"
    .into()
}

const CHAT: &[(&str, &str)] = &[
    ("You", "Make a D3 button control a D12 LED, print changes to Serial and test a press."),
    (
        "Codex",
        "## Plan\n\
         I would make **three changes**:\n\n\
         1. Configure `D3` as `INPUT_PULLUP` and `D12` as `OUTPUT`\n\
         2. Debounce the button for *20 ms* without blocking, so that a long line wraps below its own text\n   \
            - even while Serial is busy\n\
         3. Print the stable state to Serial at ~~115200~~ 9600 baud\n\n\
         ```cpp\nif (millis() - last >= 20) {\n  last = millis();\n}\n```\n\n\
         | Pin | Part | Notes |\n|---|---|---|\n| **D3** | Button | To `GND` |\n| **D12** | LED | Through 330 Ω |\n\n\
         > The wiring stays on the existing Uno and does not need a new part.\n\n\
         ---\n\
         See [millis()](https://docs.arduino.cc/language-reference/).",
    ),
    ("You", "Keep the sketch non-blocking and show the diff before applying it."),
    (
        "Codex",
        "The proposed sketch keeps the last stable level and only prints \
                 when it changes. Review the diff, then accept it or undo the edit \
                 from the sidebar. A build request still needs separate approval.",
    ),
];

const SOURCE_DIFF: &str = "\
Summary: Make the built-in LED blink without delay

Blink.ino
-   delay(500);
-   digitalWrite(LED_BUILTIN, !digitalRead(LED_BUILTIN));
+   if (millis() - last >= HALF_PERIOD_MS) {
+     last += HALF_PERIOD_MS;
+     digitalWrite(LED_BUILTIN, !digitalRead(LED_BUILTIN));
+   }

timing.h
+ #pragma once
+ constexpr unsigned HALF_PERIOD_MS = 500;
";

fn serial_text() -> String {
    let mut out = String::from("SiFlux preview · 115200 8N1 · sample stream\n");
    for i in 0..140u32 {
        use std::fmt::Write;
        let level = if i % 4 == 0 { "HIGH" } else { "LOW" };
        let line = match i % 6 {
            0 => format!("scan  D2=HIGH D3=HIGH D12={level} A0={}", 512 + i % 23),
            1 => format!("debounce  button D2 stable 8 ms · temperature {:.1} °C", 23.5 + (i % 7) as f32 / 10.),
            2 => format!("event  green channel on · duty {:>3}% · period {} µs", i % 101, 400 + i % 37),
            3 => {
                format!("serial  frame=RGB({i:03},{:03},{:03}) heap={} B", i * 3 % 256, i * 7 % 256, 2048 - i * 2)
            }
            4 => format!("warning  sample interval {} µs is below the 1 ms budget", 300 + i % 90),
            _ => format!("ok  checksum 0x{:04X}  dropped={}", i.wrapping_mul(2654435761) & 0xffff, i / 20),
        };
        let _ = writeln!(out, "[{i:04}] {line}");
    }
    out
}
