//! What each board pin is for, read from the wiring alone. A sketch can still use it differently, so
//! callers may say otherwise.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Role {
    /// Switches something, so it is checked LOW and HIGH.
    Output,
    /// Reads something, with the internal pull that the wiring needs.
    Input(Drive),
}

/// What a pin reaches through parts that pass a signal on.
#[derive(Default)]
struct Reach {
    /// Something to switch: an LED, a buzzer, a motor or a relay input.
    load: bool,
    /// Something that sets the voltage of the pin.
    source: bool,
    /// A resistor to GND or a supply, or a sensor that behaves like one.
    held: bool,
    level: bool,
    passive: bool,
    contact: bool,
    /// A contact to GND or a supply without a resistor in between. An output would short there.
    direct: bool,
    to_ground: bool,
    to_supply: bool,
}

fn reach(graph: &Design, nets: &[Vec<String>], start: usize) -> Reach {
    let mut found = Reach::default();
    let net_of = |id: &str, label: &str| {
        let pin = format!("{id}.{label}");
        nets.iter().position(|net| net.contains(&pin))
    };
    let mut seen = BTreeSet::from([start]);
    // Nets, and whether a resistor lies between them and the pin.
    let mut left = vec![(start, false)];
    while let Some((net, far)) = left.pop() {
        for pin in &nets[net] {
            let Some((id, label)) = pin.split_once('.') else { continue };
            let Some(kind) = graph.parts.get(id).map(|kind| component(kind).0) else { continue };
            let other = || terminals(kind).into_iter().flatten().copied().find(|end| *end != label);
            // Terminals the signal goes on to.
            let (ends, resists): (Vec<&str>, bool) = match kind {
                "LED" | "RGB LED" | "Buzzer" | "DC motor" => {
                    found.load = true;
                    continue;
                }
                "Relay" if label == "IN" => {
                    found.load = true;
                    continue;
                }
                "Relay" if RELAY_CONTACTS.contains(&label) => {
                    found.contact = true;
                    (if label == "COM" { vec!["NO", "NC"] } else { vec!["COM"] }, false)
                }
                "Battery" => {
                    found.source = true;
                    continue;
                }
                kind if timed(kind) => {
                    found.load |= listens(kind).contains(&label);
                    found.source |= label == "ECHO";
                    continue;
                }
                kind if powered_sensor(kind) => {
                    found.source |= label == "OUT";
                    continue;
                }
                kind if contact(kind) => {
                    found.contact = true;
                    (other().into_iter().collect(), false)
                }
                "Slide switch" => {
                    found.contact = true;
                    (if label == "C" { vec!["1", "2"] } else { vec!["C"] }, false)
                }
                "Potentiometer" => {
                    found.level = true;
                    (if label == "W" { vec!["1", "2"] } else { vec!["W"] }, true)
                }
                "Photoresistor" | "Thermistor" => {
                    found.level = true;
                    (other().into_iter().collect(), true)
                }
                "Resistor" => {
                    found.passive = true;
                    (other().into_iter().collect(), true)
                }
                "Fuse" | "Inductor" | "Diode" | "Schottky diode" | "Zener diode" => {
                    found.passive = true;
                    (other().into_iter().collect(), false)
                }
                _ => continue,
            };
            let switched = contact(kind) || matches!(kind, "Slide switch" | "Relay");
            for next in ends.into_iter().filter_map(|label| net_of(id, label)) {
                if nets[next].iter().any(|pin| is_rail(pin)) {
                    if switched {
                        found.direct |= !far;
                        let ground = nets[next].iter().any(|pin| pin == "uno.GND");
                        found.to_ground |= ground;
                        found.to_supply |= !ground;
                    } else {
                        found.held = true;
                    }
                } else if seen.insert(next) {
                    left.push((next, far || resists));
                }
            }
        }
    }
    found
}

/// The role of every wired signal pin that has a part on it.
pub(super) fn roles(graph: &Design, nets: &[Vec<String>]) -> BTreeMap<String, Role> {
    let kind = graph.parts["uno"].as_str();
    let mut roles = BTreeMap::new();
    for (index, net) in nets.iter().enumerate() {
        if net.iter().any(|pin| is_rail(pin)) {
            continue;
        }
        let found = reach(graph, nets, index);
        for pin in net.iter().filter(|pin| owner(pin) == "uno") {
            let gpio = pin.strip_prefix("uno.GPIO").and_then(|n| n.parse::<u8>().ok());
            let input_only = analog_only(kind, pin)
                || gpio.is_some_and(|n| {
                    wiring_board(kind).and_then(|id| esp_gpio_direction(id, n))
                        == Some(EspGpioDirection::InputOnly)
                });
            let adc = gpio.is_some_and(|n| graph.esp_adc.contains(&n));
            let output = !(input_only || adc || found.source || found.direct)
                && (found.load || (found.passive && !found.contact && !found.level && !pin.starts_with("uno.A")));
            let role = if output {
                Role::Output
            } else if input_only || adc || !found.contact || found.held || found.source {
                Role::Input(Drive::Floating)
            } else if found.to_supply && !found.to_ground {
                Role::Input(if has_pull_down(kind, pin) { Drive::PullDown } else { Drive::Floating })
            } else if found.to_supply && found.level {
                Role::Input(Drive::Floating)
            } else {
                Role::Input(if has_pull_up(kind, pin) { Drive::PullUp } else { Drive::Floating })
            };
            roles.insert(pin.clone(), role);
        }
    }
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The role of one pin of a board with these parts.
    fn role(board: &str, parts: &[(&str, &str)], wires: &[&str], pin: &str) -> Role {
        let mut graph = json!({"version":2,"parts":{"uno":board},"layout":{"uno":[0,0]}});
        for (id, kind) in parts {
            graph["parts"][id] = json!(kind);
            graph["layout"][id] = json!([0, 0]);
        }
        graph["wires"] = wires.iter().map(|wire| json!(wire.split_once(" - ").unwrap())).collect();
        let mut graph: Design = serde_json::from_value(graph).unwrap();
        let nets: Vec<Vec<String>> = serde_json::from_value(graph.validate().unwrap()["nets"].take()).unwrap();
        roles(&graph, &nets)[pin]
    }

    #[test]
    fn wiring_shows_what_a_pin_is_for() {
        use Role::*;
        const LED: [(&str, &str); 2] = [("l", "LED"), ("r", "Resistor")];
        const SONAR: [(&str, &str); 1] = [("d", "Distance sensor")];
        const BUTTON: [(&str, &str); 3] = [("s", "Pushbutton"), ("r", "Resistor"), ("l", "LED")];
        for (parts, wires, expected) in [
            (&LED[..], &["uno.D3 - r.1", "r.2 - l.A", "l.K - uno.GND"][..], Output),
            // The LED lights when the pin is LOW, or while a switch is closed too.
            (&LED, &["uno.5V - l.A", "l.K - r.1", "r.2 - uno.D3"], Output),
            (&BUTTON, &["uno.D3 - s.A", "s.B - r.1", "r.2 - l.A", "l.K - uno.GND"], Output),
            (&LED, &["uno.D3 - r.1", "r.2 - uno.GND"], Output),
            (&BUTTON, &["uno.D3 - s.A", "s.B - uno.GND"], Input(Drive::PullUp)),
            (&BUTTON, &["uno.D3 - r.1", "r.2 - s.A", "s.B - uno.GND"], Input(Drive::PullUp)),
            (&BUTTON, &["uno.D3 - s.A", "s.B - uno.GND", "s.A - r.1", "r.2 - uno.5V"], Input(Drive::Floating)),
            // An AVR has no pull-down for a contact to the supply.
            (&BUTTON, &["uno.D3 - s.A", "s.B - uno.5V"], Input(Drive::Floating)),
            // The button lights the LED, and the pin only looks.
            (
                &BUTTON,
                &["uno.5V - s.A", "s.B - uno.D3", "uno.D3 - r.1", "r.2 - l.A", "l.K - uno.GND"],
                Input(Drive::Floating),
            ),
            (
                &[("p", "Potentiometer")],
                &["uno.5V - p.1", "p.2 - uno.GND", "p.W - uno.D3"],
                Input(Drive::Floating),
            ),
            (
                &[("m", "Motion sensor")],
                &["uno.5V - m.VCC", "m.GND - uno.GND", "m.OUT - uno.D3"],
                Input(Drive::Floating),
            ),
            (&[("b", "Battery")], &["b.+ - uno.D3", "b.- - uno.GND"], Input(Drive::Floating)),
            (&[("s", "Slide switch")], &["uno.5V - s.1", "s.2 - uno.GND", "s.C - uno.D3"], Input(Drive::PullUp)),
            (&[("s", "Servo")], &["uno.D3 - s.SIG", "s.VCC - uno.5V", "s.GND - uno.GND"], Output),
            (&[("m", "LED matrix")], &["uno.D3 - m.CS", "m.VCC - uno.5V", "m.GND - uno.GND"], Output),
            (&[("o", OLED)], &["uno.D3 - o.SCL", "o.VCC - uno.5V", "o.GND - uno.GND"], Output),
            (&[("l", LCD)], &["uno.D3 - l.SDA", "l.VCC - uno.5V", "l.GND - uno.GND"], Output),
            (&SONAR, &["uno.D3 - d.TRIG", "uno.D4 - d.ECHO"], Output),
            (&SONAR, &["uno.D4 - d.TRIG", "uno.D3 - d.ECHO"], Input(Drive::Floating)),
            (&[("k", "Relay")], &["uno.D3 - k.IN", "k.VCC - uno.5V", "k.GND - uno.GND"], Output),
        ] {
            assert_eq!(role(UNO, parts, wires, "uno.D3"), expected, "{wires:?}");
        }
        assert_eq!(role(UNO, &LED, &["uno.A0 - r.1", "r.2 - uno.GND"], "uno.A0"), Input(Drive::Floating));
        assert_eq!(role(UNO, &LED, &["uno.A0 - r.1", "r.2 - l.A", "l.K - uno.GND"], "uno.A0"), Output);

        let button = |pin: &str, to: &str| {
            let wires = [format!("uno.{pin} - s.A"), format!("s.B - uno.{to}")];
            role("ESP esp32", &BUTTON, &[&wires[0], &wires[1]], &format!("uno.{pin}"))
        };
        assert_eq!(button("GPIO4", "3V3"), Input(Drive::PullDown));
        assert_eq!(button("GPIO4", "GND"), Input(Drive::PullUp));
        // GPIO34 to GPIO39 have no pull resistors at all.
        assert_eq!(button("GPIO34", "GND"), Input(Drive::Floating));
    }
}
