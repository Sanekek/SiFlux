//! Which parts belong to which pin, read from the wiring alone. A table can then show in one row
//! what works together.
use super::roles::Role;
use super::*;

/// A pin with its parts, or parts that no pin works with.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub pin: Option<String>,
    /// Named like loads, such as `led` or `rgb.R`. Those of an output are in the order its current
    /// takes, and it goes through all of them. Those that set an input come before the others.
    pub parts: Vec<String>,
    /// The pin reads something, or a person sets the part.
    pub input: bool,
    /// One of several ways from the pin of the lines above. It takes only a share of the current.
    pub branch: bool,
}

/// Parts in a row, without anything between them that leads elsewhere.
struct Way {
    parts: Vec<String>,
    /// It ends in something to switch, such as an LED.
    load: bool,
    /// Where it splits up.
    end: Option<usize>,
}

struct Wiring<'a> {
    graph: &'a Design,
    nets: &'a [Vec<String>],
}

impl Wiring<'_> {
    fn kind(&self, id: &str) -> &str {
        self.graph.parts.get(id).map(|kind| component(kind).0).unwrap_or_default()
    }

    fn net_of(&self, pin: &str) -> Option<usize> {
        self.nets.iter().position(|net| net.iter().any(|other| other == pin))
    }

    fn rail(&self, net: usize) -> bool {
        self.nets[net].iter().any(|pin| is_rail(pin))
    }

    /// Terminals of parts on a net, and how many board pins are there.
    fn members(&self, net: usize) -> (Vec<&str>, usize) {
        let (pins, parts): (Vec<&str>, Vec<&str>) =
            self.nets[net].iter().map(String::as_str).partition(|pin| owner(pin) == "uno");
        let real = |pin: &&str| !matches!(self.kind(owner(pin)), "Junction" | "Ground");
        (parts.into_iter().filter(real).collect(), pins.len())
    }

    /// The colors of an RGB LED have a current each. Any other part has one.
    fn names(&self, id: &str) -> Vec<String> {
        if self.kind(id) != "RGB LED" {
            return vec![id.into()];
        }
        let colors = ["R", "G", "B"].map(|color| format!("{id}.{color}"));
        colors.into_iter().filter(|color| self.net_of(color).is_some()).collect()
    }

    /// From one terminal of a part to a supply, a pin, or the next point with several parts.
    fn way(&self, start: &str) -> Way {
        let mut way = Way { parts: vec![], load: false, end: None };
        let mut at = start;
        while let Some((id, label)) = at.split_once('.') {
            let kind = self.kind(id);
            let names = if kind == "RGB LED" && label != "K" { vec![at.to_owned()] } else { self.names(id) };
            if names.iter().any(|name| way.parts.contains(name)) {
                break;
            }
            way.parts.extend(names);
            way.load |=
                matches!(kind, "LED" | "RGB LED" | "Buzzer" | "DC motor" | "Servo" | "LED matrix" | OLED | LCD)
                    || kind == "Relay" && label == "IN";
            let Some([a, b]) = terminals(kind) else { break };
            let other = format!("{id}.{}", if *a == label { b } else { a });
            let Some(net) = self.net_of(&other).filter(|net| !self.rail(*net)) else { break };
            let (parts, pins) = self.members(net);
            let mut next = parts.into_iter().filter(|pin| *pin != other);
            match (next.next(), next.next(), pins) {
                (Some(only), None, 0) => at = only,
                (Some(_), Some(_), 0) => {
                    way.end = Some(net);
                    break;
                }
                _ => break,
            }
        }
        way
    }

    /// What can set the voltage of an input, then what else is on its way.
    fn sources(&self, net: usize) -> Vec<String> {
        let mut seen = BTreeSet::from([net]);
        let mut left = std::collections::VecDeque::from([net]);
        let mut found: Vec<String> = vec![];
        while let Some(net) = left.pop_front() {
            for terminal in self.members(net).0 {
                let way = self.way(terminal);
                if way.load || way.parts.iter().any(|name| found.contains(name)) {
                    continue;
                }
                found.extend(way.parts);
                left.extend(way.end.filter(|end| seen.insert(*end)));
            }
        }
        found.sort_by_key(|id| !(self.graph.control(id).is_some() || self.kind(id) == "Battery"));
        found
    }
}

/// Outputs first, then inputs, then what people set, then all other parts. `settable` tells whether
/// a person can set a part.
pub(super) fn lines(
    graph: &Design,
    nets: &[Vec<String>],
    roles: &BTreeMap<String, Role>,
    settable: impl Fn(&str) -> bool,
) -> Vec<Line> {
    let wiring = Wiring { graph, nets };
    let mut lines = vec![];
    let mut placed: BTreeSet<String> = BTreeSet::new();
    let mut pins: Vec<_> = roles.iter().collect();
    pins.sort_by_key(|(pin, _)| pin_order(&graph.parts["uno"], pin));
    let output = |role: &Role| matches!(role, Role::Output);
    for (pin, _) in pins.iter().filter(|(_, role)| output(role)) {
        let Some(net) = wiring.net_of(pin) else { continue };
        let (terminals, sharing) = wiring.members(net);
        let mut ways: Vec<Vec<String>> = vec![];
        for terminal in &terminals {
            let mut parts = wiring.way(terminal).parts;
            // A module with several signals belongs to each of its pins.
            parts.retain(|name| timed(wiring.kind(name)) || !placed.contains(name));
            placed.extend(parts.iter().cloned());
            if !parts.is_empty() {
                ways.push(parts);
            }
        }
        let mut line = Line { pin: Some((*pin).clone()), parts: vec![], input: false, branch: false };
        if terminals.len() == 1 && sharing == 1 {
            line.parts = ways.pop().unwrap_or_default();
        }
        lines.push(line);
        lines.extend(ways.into_iter().map(|parts| Line {
            pin: Some((*pin).clone()),
            parts,
            input: false,
            branch: true,
        }));
    }
    let mut set: BTreeSet<String> = BTreeSet::new();
    for (pin, _) in pins.iter().filter(|(_, role)| !output(role)) {
        let parts = wiring.net_of(pin).map(|net| wiring.sources(net)).unwrap_or_default();
        set.extend(parts.iter().cloned());
        lines.push(Line { pin: Some((*pin).clone()), parts, input: true, branch: false });
    }
    let ids = || graph.parts.keys().filter(|id| !matches!(wiring.kind(id), "Junction" | "Ground") && *id != "uno");
    let wired = |id: &str| nets.iter().flatten().any(|pin| owner(pin) == id);
    for id in ids().filter(|id| !set.contains(*id) && wired(id) && settable(id)).cloned().collect::<Vec<_>>() {
        set.insert(id.clone());
        lines.push(Line { pin: None, parts: vec![id], input: true, branch: false });
    }
    placed.extend(set);
    for id in ids() {
        let names = wiring.names(id);
        for name in if names.is_empty() { vec![id.clone()] } else { names } {
            if placed.contains(&name) {
                continue;
            }
            let ends = terminals(wiring.kind(id)).filter(|ends| ends.len() == 2);
            let mut parts = match ends {
                // Both ways from here make one.
                Some(ends) => {
                    let [mut parts, on] = [1, 0].map(|end| wiring.way(&format!("{id}.{}", ends[end])).parts);
                    parts.reverse();
                    parts.extend(on.into_iter().skip(1));
                    parts
                }
                None => vec![name],
            };
            parts.retain(|name| placed.insert(name.clone()));
            lines.push(Line { pin: None, parts, input: false, branch: false });
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines such as `D3: r l`, with `<` before what an input reads and `+` for a branch.
    fn shown(parts: &[(&str, &str)], wires: &[&str]) -> Vec<String> {
        let mut graph = json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[0,0]}});
        for (id, kind) in parts {
            graph["parts"][id] = json!(kind);
            graph["layout"][id] = json!([0, 0]);
        }
        graph["wires"] = wires.iter().map(|wire| json!(wire.split_once(" - ").unwrap())).collect();
        let check = Bench::new(graph.to_string().as_bytes()).unwrap().check(&BTreeMap::new()).unwrap();
        let line = |line: &Line| {
            let pin = line.pin.as_deref().map_or("-", |pin| &pin[4..]);
            let sign = if line.branch { "+" } else { "" };
            format!("{sign}{pin}{} {}", if line.input { " <" } else { ":" }, line.parts.join(" "))
        };
        check.lines.iter().map(line).collect()
    }

    const LAMP: [(&str, &str); 2] = [("l", "LED"), ("r", "Resistor")];

    #[test]
    fn parts_in_series_share_the_line_of_their_pin() {
        assert_eq!(shown(&LAMP, &["uno.D3 - r.1", "r.2 - l.A", "l.K - uno.GND"]), ["D3: r l"]);
        // The LED lights while the pin is LOW.
        assert_eq!(shown(&LAMP, &["uno.5V - l.A", "l.K - r.1", "r.2 - uno.D3"]), ["D3: r l"]);
        // A junction is only a point on the wire.
        let parts = [LAMP[0], LAMP[1], ("j", "Junction")];
        assert_eq!(shown(&parts, &["uno.D3 - j.J", "j.J - r.1", "r.2 - l.A", "l.K - uno.GND"]), ["D3: r l"]);
        // Unfinished ones as well, and parts without any wire.
        assert_eq!(shown(&LAMP, &["uno.D3 - r.1"]), ["D3: r", "-: l"]);
        // Without a pin they are still together, whichever comes first by name.
        let wires = ["uno.5V - r.1", "r.2 - l.A", "l.K - uno.GND"];
        assert_eq!(shown(&LAMP, &wires), ["-: r l"]);
    }

    #[test]
    fn several_ways_from_a_pin_have_a_line_each() {
        let parts = [("a", "LED"), ("b", "LED"), ("r", "Resistor"), ("s", "Resistor")];
        let wires = [
            "uno.D3 - r.1",
            "uno.D3 - s.1",
            "r.2 - a.A",
            "s.2 - b.A",
            "a.K - uno.GND",
            "b.K - uno.GND",
            "uno.D10 - rgb.R",
            "uno.D9 - rgb.G",
            "rgb.K - uno.GND",
        ];
        let parts: Vec<_> = parts.into_iter().chain([("rgb", "RGB LED")]).collect();
        assert_eq!(shown(&parts, &wires), ["D3: ", "+D3: r a", "+D3: s b", "D9: rgb.G", "D10: rgb.R"]);
    }

    #[test]
    fn inputs_have_what_sets_them_first() {
        let parts = [("b", "Pushbutton"), ("c", "Capacitor"), ("a", "Resistor"), ("p", "Potentiometer")];
        let wires = [
            // A pull-up, and a filter between the button and the pin.
            "uno.D2 - a.1",
            "a.2 - b.A",
            "b.B - uno.GND",
            "c.1 - b.A",
            "c.2 - uno.GND",
            "p.1 - uno.5V",
            "p.2 - uno.GND",
            "p.W - uno.A0",
        ];
        assert_eq!(shown(&parts, &wires), ["D2 < b a c", "A0 < p"]);
        // The button lights the LED, and the pin only looks.
        let parts = [LAMP[0], LAMP[1], ("b", "Pushbutton")];
        let wires = ["uno.5V - b.A", "b.B - uno.D3", "uno.D3 - r.1", "r.2 - l.A", "l.K - uno.GND"];
        assert_eq!(shown(&parts, &wires), ["D3 < b", "-: r l"]);
        // It interrupts an output here, so it has a line of its own to be set in.
        let wires = ["uno.D3 - b.A", "b.B - r.1", "r.2 - l.A", "l.K - uno.GND"];
        assert_eq!(shown(&parts, &wires), ["D3: b r l", "- < b"]);
        // The distance sensor belongs to both of its pins, and has nothing to set.
        let wires = ["uno.D3 - d.TRIG", "uno.D4 - d.ECHO", "d.VCC - uno.5V", "d.GND - uno.GND"];
        assert_eq!(shown(&[("d", "Distance sensor")], &wires), ["D3: d", "D4 < d"]);
        let wires = ["uno.D11 - m.DIN", "uno.D13 - m.CLK", "uno.D10 - m.CS", "uno.D9 - n.CS", "uno.D11 - n.DIN"];
        let found = shown(&[("m", "LED matrix"), ("n", "LED matrix")], &wires);
        assert_eq!(found, ["D9: n", "D10: m", "D11: ", "+D11: m", "+D11: n", "D13: m"]);
    }

    #[test]
    fn a_relay_belongs_to_its_input_and_not_to_its_load() {
        let parts = [("k", "Relay"), ("m", "DC motor"), ("v", "Battery")];
        let wires =
            ["uno.D3 - k.IN", "k.VCC - uno.5V", "k.GND - uno.GND", "v.+ - k.COM", "k.NO - m.+", "m.- - v.-"];
        let found = shown(&parts, &wires);
        assert_eq!(found[0], "D3: k");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[1].contains('m') && found[1].contains('v'), "{found:?}");
    }
}
