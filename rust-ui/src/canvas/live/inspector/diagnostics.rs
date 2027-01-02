//! Keep the engine's validation result authoritative. Additional observations
//! are advisory and never decide whether firmware may run.
use super::*;
use embedded_lab::desktop::IssueSeverity;

pub(super) struct Issue {
    message: String,
    target: Option<String>,
    severity: IssueSeverity,
}

fn known_target(info: &Value, target: &str) -> bool {
    if let Some((id, pin)) = target.split_once('.') {
        info["pins"][id].as_array().is_some_and(|pins| pins.iter().any(|v| v == pin))
    } else {
        target != "uno" && info["components"].get(target).is_some()
    }
}

pub(super) fn inspect(info: &Value, rows: &[Row]) -> Vec<Issue> {
    let mut issues = vec![];
    let board = info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
    let engine_issues = embedded_lab::desktop::issues(info);
    for item in &engine_issues {
        let target = item.targets.iter().find(|target| known_target(info, target)).cloned();
        issues.push(Issue { message: item.summary(), target, severity: item.severity });
    }
    for row in rows {
        let Some(label) = row.pin.strip_prefix("uno.") else { continue };
        if row.ends.is_empty() {
            continue;
        }
        let name = &row.name;
        let mut warn = |message: String| {
            issues.push(Issue { message, target: Some(row.pin.clone()), severity: IssueSeverity::Warning });
        };
        if label.starts_with('D') || label.starts_with("GPIO") {
            for end in &row.ends {
                let id = part(end);
                let already_reported =
                    engine_issues.iter().any(|item| item.targets.iter().any(|t| t == end || t == id));
                if !already_reported
                    && info["components"][id]["kind"] == "LED"
                    && end.ends_with(".A")
                    && rows.iter().any(|r| r.pin == "uno.GND" && r.ends.contains(&format!("{id}.K")))
                {
                    warn(format!("{name} · {id} has no series resistor. Add one between the output and LED."));
                }
            }
        }
        if embedded_lab::desktop::simulated_serial(board, label) {
            warn(format!(
                "{name} · The simulator needs this pin if the sketch uses Serial. On the board Serial uses USB."
            ));
        }
        if let Some(board) = embedded_lab::desktop::wiring_board(board) {
            if let Some(n) = label.strip_prefix("GPIO").and_then(|s| s.parse().ok())
                && let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, n)
                && let Some(message) = cap.warning()
            {
                warn(format!("{name} · {message}. Use an ADC1 pin for firmware reads."));
            }
            let port = match label {
                "D0" | "D1" => Some(if matches!(board, "leonardo" | "micro") { "Serial1" } else { "Serial" }),
                "D18" | "D19" if board.starts_with("mega") => Some("Serial1"),
                "D16" | "D17" if board.starts_with("mega") => Some("Serial2"),
                "D14" | "D15" if board.starts_with("mega") => Some("Serial3"),
                _ => None,
            };
            if let Some(port) = port
                && matches!(row.group, INPUT | OUTPUT)
            {
                warn(format!(
                    "{name} · Shared with {port}. Move this connection if the sketch enables that port."
                ));
            }
        }
    }
    issues
}

pub(super) fn row_mismatch(row: &Row, sample: Sample, stale: bool) -> Option<&'static str> {
    // The I2C controller drives its pins itself.
    if !sample.ready || stale || !matches!(row.group, INPUT | OUTPUT) || row.mode == "I2C" {
        return None;
    }
    let is_output = sample.outputs & (1 << row.number) != 0;
    if is_output == (row.group == OUTPUT) {
        return None;
    }
    Some(if row.group == OUTPUT {
        "Output currently undriven. Check initialization and pinMode."
    } else {
        "Contact pin sampled as output. Check the input mode."
    })
}

pub(super) fn show(ui: &mut Ui, s: &Inspector, sample: Sample, stale: bool) -> Option<String> {
    let mut target = None;
    let mismatches: Vec<_> =
        s.rows.iter().filter_map(|r| row_mismatch(r, sample, stale).map(|msg| (r, msg))).collect();
    let count = s.issues.len() + mismatches.len();
    if count == 0 {
        return None;
    }
    Frame::NONE
        .fill(GOLD.gamma_multiply(0.10))
        .stroke(Stroke::new(1_f32, GOLD.gamma_multiply(0.35)))
        .corner_radius(2)
        .inner_margin(Margin::symmetric(7, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            CollapsingHeader::new(RichText::new(format!("Wiring checks  {count}")).size(11.5).color(GOLD))
                .id_salt("checks")
                .default_open(false)
                .show(ui, |ui| {
                    let name = |pin: &str| match s.rows.iter().find(|row| row.pin == pin) {
                        Some(row) if pin.starts_with("uno.") => row.name.clone(),
                        _ => pin.to_owned(),
                    };
                    let mut line = |text: &str, pin: Option<&str>, severity: IssueSeverity| {
                        let color = match severity {
                            IssueSeverity::Error => Color32::LIGHT_RED,
                            IssueSeverity::Warning => GOLD,
                            IssueSeverity::Incomplete => MUTED,
                        };
                        ui.colored_label(color, text);
                        if let Some(pin) = pin
                            && ui.small_button(format!("Locate {}", name(pin))).clicked()
                        {
                            target = Some(pin.to_owned());
                        }
                    };
                    for issue in &s.issues {
                        line(&issue.message, issue.target.as_deref(), issue.severity);
                    }
                    for (r, message) in &mismatches {
                        line(&format!("{} · {message}", r.name), Some(&r.pin), IssueSeverity::Warning);
                    }
                });
        });
    target
}

#[test]
fn checks_link_only_to_known_targets_and_distinguish_advice() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","red":"LED"},
        "layout":{"uno":[350,30],"red":[30,50]},
        "wires":[["uno.D5","red.A"],["red.K","uno.GND"]]});
    let canvas = Canvas::load(&graph).unwrap();
    let issues = &canvas.inspector.issues;
    // The engine already reports the missing series resistor on red.A; do not duplicate it.
    let series: Vec<_> = issues.iter().filter(|d| d.message.contains("series resistor")).collect();
    assert_eq!(series.len(), 1);
    assert_eq!(series[0].severity, IssueSeverity::Warning);
    assert_eq!(series[0].target.as_deref(), Some("red.A"));
    // On a board without digital simulation, the inspector still warns about a bare LED on its pin.
    let esp8266 = json!({"version":2,"parts":{"uno":"ESP d1-mini","red":"LED"},
        "layout":{"uno":[350,30],"red":[30,50]},
        "wires":[["uno.GPIO5","red.A"],["red.K","uno.GND"]]});
    let esp_canvas = Canvas::load(&esp8266).unwrap();
    assert!(esp_canvas.inspector.issues.iter().any(|d| d.severity == IssueSeverity::Warning
        && d.message.contains("series resistor")
        && d.target.as_deref() == Some("uno.GPIO5")));
    let mut info = canvas.info.clone();
    info["issues"] = json!([{"severity":"incomplete","targets":["red.A"],"title":"red.A is unwired"}]);
    assert_eq!(inspect(&info, &canvas.inspector.rows)[0].target.as_deref(), Some("red.A"));
    info["issues"] = json!([{"severity":"warning","targets":["nope.X"],"title":"Unknown endpoint"}]);
    assert_eq!(inspect(&info, &canvas.inspector.rows)[0].target, None);
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","pb":"Pushbutton"},
        "layout":{"uno":[350,30],"pb":[30,50]},
        "wires":[["uno.D0","pb.A"],["pb.B","uno.GND"]]});
    let canvas = Canvas::load(&graph).unwrap();
    assert!(canvas.inspector.issues.iter().any(|d| d.severity == IssueSeverity::Warning
        && d.message.contains("Serial")
        && d.target.as_deref() == Some("uno.D0")));
    // Pins have the names that the board prints. Only the simulator has Serial on them.
    let canvas = Canvas::load(&json!({"version":2,"parts":{"uno":"ESP nano-esp32","pb":"Pushbutton"},
        "layout":{"uno":[350,30],"pb":[30,50]},
        "wires":[["uno.GPIO43","pb.A"],["pb.B","uno.GND"]]}))
    .unwrap();
    let [issue] = &canvas.inspector.issues[..] else { panic!("one warning") };
    assert!(issue.message.starts_with("D1 · The simulator needs this pin"), "{}", issue.message);
    assert_eq!(issue.target.as_deref(), Some("uno.GPIO43"));
    let row = canvas.inspector.rows.iter().find(|row| row.pin == "uno.GPIO43").unwrap();
    assert!(row.name == "D1" && row.search.contains("gpio43"));
    assert!(canvas.wire_color("D1").is_some() && canvas.wire_color("D2").is_none());
}
