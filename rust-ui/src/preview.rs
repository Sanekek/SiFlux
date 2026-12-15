//! Dev-only visual scenarios. Everything here is sample data: opening a
//! preview never reads a project, starts a tool or touches a device.
use crate::{App, Dialog, Project, Result, canvas, run::Monitor, theme::*};
use eframe::egui::*;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    CircuitDiff,
    SerialBurst,
    BuildFailure,
    D13Trace,
    ChatReply,
    SourceDiff,
}

impl Scenario {
    pub const ALL: [Self; 6] = [
        Self::CircuitDiff,
        Self::SerialBurst,
        Self::BuildFailure,
        Self::D13Trace,
        Self::ChatReply,
        Self::SourceDiff,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::CircuitDiff => "Circuit diff",
            Self::SerialBurst => "Serial burst",
            Self::BuildFailure => "Build failure",
            Self::D13Trace => "D13 trace",
            Self::ChatReply => "Chat reply",
            Self::SourceDiff => "Source diff",
        }
    }
}

enum Content {
    Review(Box<canvas::Review>),
    Monitor(Box<Monitor>),
    Chat(ChatPreview),
    SourceDiff(&'static str),
}

struct ChatPreview {
    messages: Vec<(&'static str, &'static str)>,
    status: &'static str,
}

pub struct Preview {
    scenario: Scenario,
    content: Content,
}

impl Preview {
    pub fn new(scenario: Scenario) -> Result<Self> {
        let content = match scenario {
            Scenario::CircuitDiff => Content::Review(circuit_diff()?),
            Scenario::SerialBurst => {
                Content::Monitor(Box::new(Monitor::preview_serial(serial_text())))
            }
            Scenario::BuildFailure => {
                Content::Monitor(Box::new(Monitor::preview_build(build_log())))
            }
            Scenario::D13Trace => {
                let mut monitor = Monitor::default();
                monitor.replay(false)?;
                monitor.tab = 1;
                Content::Monitor(Box::new(monitor))
            }
            Scenario::ChatReply => Content::Chat(chat_preview()),
            Scenario::SourceDiff => Content::SourceDiff(source_diff()),
        };
        Ok(Self { scenario, content })
    }

    /// Returns false when the preview asks to close.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let r = ui.max_rect();
        text(
            ui.painter(),
            r.left_top() + vec2(2., 8.),
            Align2::LEFT_TOP,
            &format!("Dev preview · {}", self.scenario.title()),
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
                let split = content.left() + (content.width() * 0.29).min(350.);
                let mut side = pane(
                    ui,
                    Rect::from_min_max(content.min, pos2(split - 14., content.bottom())),
                    "dev-preview-list",
                );
                side.heading(self.scenario.title());
                side.add_space(10.);
                review.list(&mut side);
                let mut board = pane(
                    ui,
                    Rect::from_min_max(pos2(split, content.top()), content.max),
                    "dev-preview-board",
                );
                if review.show(&mut board) == Some(false) {
                    return false;
                }
            }
            Content::Monitor(monitor) => {
                let mut body = pane(ui, content, "dev-preview-monitor");
                monitor.output(&mut body, false, false);
            }
            Content::Chat(chat) => {
                let mut body = pane(ui, content, "dev-preview-chat");
                ScrollArea::vertical().show(&mut body, |ui| {
                    ui.heading("Codex conversation");
                    ui.add_space(8.);
                    for (role, text) in &chat.messages {
                        ui.add_space(9.);
                        ui.colored_label(if *role == "You" { MUTED } else { crate::TEAL }, *role);
                        ui.add(Label::new(*text).wrap().selectable(true));
                    }
                    if !chat.status.is_empty() {
                        ui.add_space(8.);
                        ui.add(Label::new(RichText::new(chat.status).color(INK)).wrap());
                    }
                });
            }
            Content::SourceDiff(diff) => {
                let mut body = pane(ui, content, "dev-preview-diff");
                body.heading("Proposed sketch change");
                body.add_space(8.);
                ScrollArea::both().show(&mut body, |ui| {
                    ui.monospace(*diff);
                });
            }
        }
        true
    }
}

impl App {
    pub fn open_preview(&mut self, scenario: Scenario) {
        match Preview::new(scenario) {
            Ok(preview) => self.dialog = Some(Dialog::Preview(Box::new(preview))),
            Err(e) => self.notice = e.to_string(),
        }
    }
}

fn circuit_diff() -> Result<Box<canvas::Review>> {
    let before = Project::new("RGB");
    let mut after = before.clone();
    let graph = after
        .graph
        .as_mut()
        .ok_or("The RGB example is missing its circuit")?;
    graph["properties"]["r2"] = json!({"ohms": 470});
    graph["properties"]["amber"] = json!({"color": "amber"});
    graph["layout"]["green"] = json!([630, 170]);
    graph["layout"]["r4"] = json!([520, 360]);
    graph["layout"]["amber"] = json!([630, 360]);
    for key in ["parts", "layout", "properties"] {
        if let Some(map) = graph[key].as_object_mut() {
            map.remove("pull");
        }
    }
    if let Some(wires) = graph["wires"].as_array_mut() {
        wires.retain(|wire| {
            !wire.as_array().is_some_and(|pins| {
                pins.iter()
                    .any(|pin| pin.as_str().is_some_and(|pin| pin.starts_with("pull.")))
            })
        });
        for wire in wires.iter_mut() {
            let green = wire.as_array().is_some_and(|pins| {
                pins.iter().any(|pin| pin.as_str() == Some("uno.D12"))
                    && pins.iter().any(|pin| pin.as_str() == Some("r2.2"))
            });
            if green {
                for pin in wire.as_array_mut().into_iter().flatten() {
                    if pin.as_str() == Some("uno.D12") {
                        *pin = json!("uno.D11");
                    }
                }
            }
        }
        wires.extend([
            json!(["uno.D6", "r4.1"]),
            json!(["r4.2", "amber.A"]),
            json!(["amber.K", "uno.GND"]),
        ]);
    }
    graph["parts"]["r4"] = json!("Resistor");
    graph["parts"]["amber"] = json!("LED");
    after.check()?;
    let diff = "\
Reconnect the green channel to D11, raise its resistor,
remove the pull-up and add an amber channel on D6

r2  ·  Resistor
- 330 Ω
+ 470 Ω

green  ·  Green LED
- layout [630, 160]
+ layout [630, 170]

pull  ·  10 kΩ pull-up
- removed

r4  ·  Resistor
+ 330 Ω

amber  ·  LED
+ amber

wires
- pull.1 ↔ uno.5V
- pull.2 ↔ a.A
- r2.2 ↔ uno.D12
+ r2.2 ↔ uno.D11
+ uno.D6 ↔ r4.1
+ r4.2 ↔ amber.A
+ amber.K ↔ uno.GND
";
    Ok(canvas::Review::new(&before, &after, diff.into())?.preview())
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

fn chat_preview() -> ChatPreview {
    ChatPreview {
        messages: vec![
            (
                "You",
                "Make a D3 button control a D12 LED, print changes to Serial and test a press.",
            ),
            (
                "Codex",
                "I would make three changes:\n\n\
                 • configure D3 as INPUT_PULLUP and D12 as OUTPUT\n\
                 • debounce the button for 20 ms without blocking\n\
                 • print the stable state to Serial at 9600 baud\n\n\
                 The loop uses millis() so button presses are not delayed by \
                 other work. The wiring stays on the existing Uno and does not \
                 need a new part.",
            ),
            (
                "You",
                "Keep the sketch non-blocking and show the diff before applying it.",
            ),
            (
                "Codex",
                "The proposed sketch keeps the last stable level and only prints \
                 when it changes. Review the diff, then accept it or undo the edit \
                 from the sidebar. A build request still needs separate approval.",
            ),
        ],
        status: "Applied to editor · unsaved",
    }
}

fn source_diff() -> &'static str {
    "\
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
"
}

fn serial_text() -> String {
    let mut out = String::from("SiFlux preview · 115200 8N1 · sample stream\n");
    for i in 0..140u32 {
        match i % 6 {
            0 => out.push_str(&format!(
                "[{i:04}] scan  D2={} D3={} D12={} A0={}\n",
                if i % 2 == 0 { "HIGH" } else { "LOW" },
                if i % 3 == 0 { "HIGH" } else { "LOW" },
                if i % 4 == 0 { "HIGH" } else { "LOW" },
                512 + i % 23
            )),
            1 => out.push_str(&format!(
                "[{i:04}] debounce  button D2 stable 8 ms · temperature {:.1} °C\n",
                23.5 + (i % 7) as f32 / 10.
            )),
            2 => out.push_str(&format!(
                "[{i:04}] event  green channel {} · duty {:>3}% · period {} µs\n",
                if i % 2 == 0 { "on" } else { "off" },
                i % 101,
                400 + i % 37
            )),
            3 => out.push_str(&format!(
                "[{i:04}] serial  frame=RGB({:03},{:03},{:03}) heap={} B\n",
                i % 256,
                (i * 3) % 256,
                (i * 7) % 256,
                2048 - i * 2
            )),
            4 => out.push_str(&format!(
                "[{i:04}] warning  sample interval {} µs is below the 1 ms budget\n",
                300 + i % 90
            )),
            _ => out.push_str(&format!(
                "[{i:04}] ok  checksum 0x{:04X}  dropped={}\n",
                i.wrapping_mul(2654435761) & 0xffff,
                i / 20
            )),
        }
    }
    out
}
