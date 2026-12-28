//! Asks an assistant for circuits, to see how well it places the parts.
use super::{Agent, provider::*};
use crate::{Project, tests::named};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

/// The name, the example that it changes or none, the text and the parts.
type Request = (&'static str, &'static str, &'static str, &'static [(&'static str, usize)]);

/// What to ask for, and what the circuit needs at least. The ones that start with "new" are not for tuning.
const REQUESTS: &[Request] = &[
    (
        "traffic",
        "",
        "Build a traffic light with a red, an amber and a green LED, and a button for pedestrians.",
        &[("LED", 3), ("Resistor", 3), ("Pushbutton", 1)],
    ),
    ("keypad", "", "Build a 4x4 keypad from 16 single pushbuttons in rows and columns.", &[("Pushbutton", 16)]),
    (
        "motor",
        "",
        "A relay should switch a DC motor with its own 6 V battery when a distance sensor sees something close. \
         Protect the relay contacts with a diode at the motor.",
        &[("Relay", 1), ("DC motor", 1), ("Battery", 1), ("Distance sensor", 1), ("Diode", 1)],
    ),
    (
        "night",
        "",
        "Build a night light: a white LED that goes on when a photoresistor gets dark, with a potentiometer for \
         the threshold.",
        &[("LED", 1), ("Resistor", 2), ("Photoresistor", 1), ("Potentiometer", 1)],
    ),
    (
        "weather",
        "",
        "Show the temperature of a thermistor on an OLED display, with a button that switches between °C and °F.",
        &[("Thermistor", 1), ("Resistor", 1), ("OLED display", 1), ("Pushbutton", 1)],
    ),
    (
        "mixer",
        "",
        "Mix the color of an RGB LED with three potentiometers.",
        &[("RGB LED", 1), ("Resistor", 3), ("Potentiometer", 3)],
    ),
    ("running", "", "Build a running light with 8 LEDs.", &[("LED", 8), ("Resistor", 8)]),
    (
        "alarm",
        "",
        "Build an alarm: a motion sensor, a buzzer, a red and a green LED, and a switch that turns it on.",
        &[("Motion sensor", 1), ("Buzzer", 1), ("LED", 2), ("Resistor", 2), ("Switch", 1)],
    ),
    (
        "gate",
        "",
        "Build a gate with a servo, an LCD display for its state, a potentiometer for the speed, two buttons for \
         open and close, and two limit switches.",
        &[("Servo", 1), ("LCD display", 1), ("Potentiometer", 1), ("Pushbutton", 2), ("Limit switch", 2)],
    ),
    (
        "extend",
        "RGB",
        "Add a buzzer and a photoresistor with its divider to this circuit.",
        &[("Buzzer", 1), ("Photoresistor", 1)],
    ),
    ("new-dice", "", "Build an electronic dice with 7 LEDs and a button.", &[("LED", 7), ("Pushbutton", 1)]),
    (
        "new-plant",
        "",
        "Water a plant: a moisture sensor, a relay that switches a pump motor with its own battery, a red LED for \
         an empty tank and a limit switch in the tank.",
        &[("Moisture sensor", 1), ("Relay", 1), ("DC motor", 1), ("Battery", 1), ("LED", 1), ("Limit switch", 1)],
    ),
    (
        "new-parking",
        "",
        "Build a parking helper with a distance sensor, a buzzer and a green, an amber and a red LED.",
        &[("Distance sensor", 1), ("Buzzer", 1), ("LED", 3), ("Resistor", 3)],
    ),
    (
        "new-simon",
        "",
        "Build a Simon game with four LEDs in different colors, a button for each of them and a buzzer.",
        &[("LED", 4), ("Resistor", 4), ("Pushbutton", 4), ("Buzzer", 1)],
    ),
    (
        "new-extend",
        "Analog",
        "Add two LEDs that show if the value is low or high, and an OLED display for the value.",
        &[("LED", 2), ("Resistor", 2), ("OLED display", 1)],
    ),
];

/// Saves the circuits in the `in` of the folder `SIFLUX_ROUTES`, where `routing_report` scores and draws them.
/// `SIFLUX_ASSISTANT` can be `codex`, `SIFLUX_ONLY` picks requests by the starts of their names, and
/// `SIFLUX_RUNS` asks each one more than once.
#[test]
#[ignore = "account: Claude Code or Codex with 10 requests"]
fn placement_circuits() {
    let folder = PathBuf::from(std::env::var_os("SIFLUX_ROUTES").expect("SIFLUX_ROUTES")).join("in");
    std::fs::create_dir_all(&folder).unwrap();
    let codex = std::env::var("SIFLUX_ASSISTANT").is_ok_and(|name| name == "codex");
    let provider = if codex { Provider::Codex } else { Provider::ClaudeCode };
    let model = provider.builtin().remove(0).id;
    let only = std::env::var("SIFLUX_ONLY").ok();
    let picked = |name: &str| match &only {
        Some(only) => only.split(',').any(|start| name.starts_with(start)),
        None => !name.starts_with("new"),
    };
    let runs: usize = std::env::var("SIFLUX_RUNS").map_or(1, |runs| runs.parse().unwrap());
    let all: Vec<_> =
        (1..=runs).flat_map(|run| REQUESTS.iter().filter(|r| picked(r.0)).map(move |r| (run, r))).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((run, (name, example, text, needs))) = all.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let project = start(example);
                    let text = format!("{text} Only the wiring, leave the code as it is.");
                    let mut agent = Agent::default();
                    agent.provider = provider;
                    agent.set_calculates(false);
                    let prompt = agent.prompt(&project, named("uno"), &text, None, false).unwrap();
                    let choice = Choice { effort: None, name: model.clone(), key: None, session: Arc::default() };
                    let start = Instant::now();
                    let reply = provider.request(&prompt, &[], &choice, false, &AtomicBool::default(), &|_| {});
                    let seconds = start.elapsed().as_secs();
                    match reply {
                        Ok(reply) => {
                            std::fs::write(folder.with_file_name(format!("{name}-{run}.reply")), &reply).unwrap();
                            println!(
                                "{name}-{run} {seconds} s {}",
                                judge(&folder, name, *run, &project, &reply, needs)
                            );
                        }
                        Err(error) => println!("{name}-{run} {seconds} s failed: {error}"),
                    }
                }
            });
        }
    });
}

/// Checks the replies that `placement_circuits` saved in `SIFLUX_ROUTES` again, and saves the requests that
/// would correct them. They are only sent if `SIFLUX_ASSISTANT` names who gets them. Otherwise it uses the
/// correction from the last time, if there is one.
#[test]
#[ignore = "host: replies of placement_circuits"]
fn placement_replies() {
    let folder = PathBuf::from(std::env::var_os("SIFLUX_ROUTES").expect("SIFLUX_ROUTES")).join("in");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, example, text, needs) in REQUESTS {
        for run in 1..10 {
            let file = |end: &str| folder.with_file_name(format!("{name}-{run}.{end}"));
            let Ok(reply) = std::fs::read_to_string(file("reply")) else { continue };
            let project = start(example);
            let mut asked = String::new();
            let start = Instant::now();
            let reply =
                super::correct::correct(&project, false, &json!(text), reply, &AtomicBool::default(), |prompt| {
                    asked = format!("asked with {} bytes; ", prompt.len());
                    std::fs::write(file("prompt"), prompt).unwrap();
                    let answer = if let Some((provider, choice)) = assistant() {
                        let answer =
                            provider.request(prompt, &[], &choice, false, &AtomicBool::default(), &|_| {});
                        let answer = answer.map_err(|error| error.to_string())?;
                        std::fs::write(file("correction"), &answer).unwrap();
                        answer
                    } else {
                        std::fs::read_to_string(file("correction")).map_err(|_| "Not sent")?
                    };
                    asked += &format!("got {} bytes; ", answer.len());
                    Ok(answer)
                });
            let checked = start.elapsed().as_millis();
            let result = judge(&folder, name, run, &project, &reply, needs);
            println!("{name}-{run} {} ms {checked} ms {asked}{result}", start.elapsed().as_millis() - checked);
        }
    }
}

/// Who gets the requests: `SIFLUX_ASSISTANT` is `codex` or `claude`.
fn assistant() -> Option<(Provider, Choice)> {
    let provider = match std::env::var("SIFLUX_ASSISTANT").ok()?.as_str() {
        "codex" => Provider::Codex,
        _ => Provider::ClaudeCode,
    };
    let name = provider.builtin().remove(0).id;
    Some((provider, Choice { effort: None, name, key: None, session: Arc::default() }))
}

fn start(example: &str) -> Project {
    let mut project = Project::new(if example.is_empty() { "Circuit" } else { example });
    if example.is_empty() {
        project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[60,30]},"wires":[]}));
    }
    project
}

/// Saves the circuit of a reply and says what is wrong with it.
fn judge(
    folder: &Path,
    name: &str,
    run: usize,
    project: &Project,
    reply: &str,
    needs: &[(&str, usize)],
) -> String {
    let edit = project.response(reply, false, true).and_then(|reply| reply.edit.ok_or_else(|| "No edit".into()));
    match edit {
        Ok((next, _)) => {
            let graph = next.graph.unwrap_or_default();
            std::fs::write(folder.join(format!("{name}-{run}.json")), graph.to_string()).unwrap();
            flaws(&graph, needs).join("; ")
        }
        Err(error) => format!("refused: {error}"),
    }
}

/// Missing parts, pins without a wire and what the circuit check finds.
fn flaws(graph: &Value, needs: &[(&str, usize)]) -> Vec<String> {
    let parts = graph["parts"].as_object().unwrap();
    let count = |kind: &str| parts.values().filter(|value| *value == kind).count();
    let missing = needs.iter().filter(|(kind, least)| count(kind) < *least);
    let mut flaws: Vec<_> = missing.map(|(kind, least)| format!("{kind} {} of {least}", count(kind))).collect();
    let loose = parts.keys().filter(|id| {
        let of = |pin: &Value| pin.as_str().unwrap().split_once('.').unwrap().0 == *id;
        !graph["wires"].as_array().unwrap().iter().flat_map(|wire| wire.as_array().unwrap()).any(of)
    });
    flaws.extend(loose.map(|id| format!("{id} has no wire")));
    match super::calculate::report(graph, &[]) {
        Ok(report) => flaws.extend(
            report["check"]["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|finding| finding["severity"] != "note")
                .map(|finding| format!("{} {}", finding["severity"], finding["text"])),
        ),
        Err(error) => flaws.push(error.to_string()),
    }
    flaws
}

/// The numbers and the example in the instructions have to fit the parts as they are drawn.
#[test]
fn instructions_fit_the_drawing() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","SW1":"Pushbutton","R1":"Resistor","LED1":"LED"},
        "layout":{"uno":[60,30],"SW1":[-173,64],"R1":[347,24],"LED1":[527,24]},
        "properties":{"R1":{"ohms":330},"LED1":{"color":"red"}},
        "wires":[["SW1.B","uno.D2"],["SW1.A","uno.GND"],["uno.D8","R1.1"],["R1.2","LED1.A"],["LED1.K","uno.GND"]]});
    let mut project = Project::new("Circuit");
    project.graph = Some(graph.clone());
    let guidance = super::context(&project, named("uno")).unwrap().1;
    for text in ["Pushbutton SW1 at -173,64", "Resistor R1 at 347,24", "LED1 at 527,24", "x+73, y+56"] {
        assert!(guidance.contains(text), "{text}");
    }
    let middle = embedded_lab::desktop::part_offset;
    for kind in ["Resistor", "LED", "Pushbutton", "Buzzer", "Motion sensor", "Thermistor", "OLED display"] {
        assert_eq!(middle(kind), [73, 56], "{kind}");
    }
    for kind in ["RGB LED", "Relay", "Servo", "Distance sensor", "LCD display"] {
        assert_eq!(middle(kind), [73, 76], "{kind}");
    }
    assert_eq!(middle("Potentiometer"), [73, 42]);
    assert!(flaws(&graph, &[]).is_empty());
    let canvas = crate::canvas::Canvas::load(&graph).unwrap();
    assert_eq!(canvas.board_size(), eframe::egui::vec2(180., 152.));
    // Level pins have straight wires.
    for [pin, other] in [["uno.D2", "SW1.B"], ["uno.D8", "R1.1"], ["R1.2", "LED1.A"]] {
        assert_eq!(canvas.pin_at(pin).y, canvas.pin_at(other).y, "{pin} and {other}");
    }
    assert_eq!([canvas.pin_at("uno.D8").y, canvas.pin_at("uno.D2").y], [30. + 50., 30. + 90.]);
}
