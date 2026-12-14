//! Version 1 is a fixed Uno parts kit. Only the pin graph has electrical meaning.
use crate::{CLOCK, END, Event, Trace, live::sha};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const SOURCE: &str = include_str!("../fixtures/button.ino");
pub const KIT: &str = include_str!("../fixtures/button.json");
const TIMES: [u64; 5] = [0, CLOCK / 2, CLOCK, 2 * CLOCK, 3 * CLOCK];
const LIMIT: u64 = CLOCK / 1000;
type Wire = [String; 2];
type Nets = Vec<BTreeSet<String>>;
type Error = &'static str;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    version: u8,
    parts: BTreeMap<String, String>,
    layout: BTreeMap<String, [i32; 2]>,
    wires: Vec<Wire>,
}

pub fn example() -> Graph {
    // The bundled graph is checked by kit_and_order.
    serde_json::from_str(KIT).expect("built-in circuit schema")
}

fn pins() -> Value {
    json!({"uno":["5V","D2","GND","D13","3V3"],"sw":["A","B"],"r1":["1","2"],"r2":["1","2"],"led":["A","K"]})
}

fn merge(nets: &mut Nets, [a, b]: &Wire) {
    let mut joined = BTreeSet::from([a.clone(), b.clone()]);
    nets.retain(|net| {
        if net.contains(a) || net.contains(b) {
            joined.extend(net.iter().cloned());
            false
        } else {
            true
        }
    });
    nets.push(joined);
}

impl Graph {
    pub fn normalize(&mut self) -> Result<(), Error> {
        if self.version != 1
            || self.parts != example().parts
            || self.layout.keys().ne(self.parts.keys())
            || self
                .layout
                .values()
                .flatten()
                .any(|x| !(-4096..=4096).contains(x))
            || self.wires.len() > 32
        {
            return Err("invalid kit, layout, version or wire count");
        }
        let catalog = pins();
        for wire in &mut self.wires {
            wire.sort();
            if wire[0] == wire[1] {
                return Err("choose two different pins");
            }
            for pin in wire {
                let (id, label) = pin.split_once('.').ok_or("missing pin")?;
                if !catalog[id]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|v| v == label))
                {
                    return Err("unknown pin");
                }
            }
        }
        self.wires.sort();
        if self.wires.windows(2).any(|w| w[0] == w[1]) {
            return Err("duplicate wire");
        }
        Ok(())
    }

    pub fn empty() -> Self {
        let mut graph = example();
        graph.wires.clear();
        graph
    }

    pub fn toggle(&self, mut wire: Wire) -> Result<Self, Error> {
        wire.sort();
        let mut next = self.clone();
        if let Some(i) = next.wires.iter().position(|w| w == &wire) {
            next.wires.remove(i);
        } else {
            next.wires.push(wire);
        }
        next.normalize()?;
        Ok(next)
    }

    fn nets(&self) -> Nets {
        let mut nets = Vec::new();
        for wire in &self.wires {
            merge(&mut nets, wire)
        }
        nets.sort();
        nets
    }

    pub fn describe(&self) -> Value {
        let error = self.schedule().err();
        let nets = self.nets();
        json!({"graph":self,"pins":pins(),"nets":nets,"issue":error,"ready":error.is_none(),
            "connectivity_sha256":sha(json!([self.version,self.parts,nets]).to_string().as_bytes())})
    }

    pub fn schedule(&self) -> Result<Vec<(u64, bool)>, String> {
        let nets = self.nets();
        let mut pressed = nets.clone();
        merge(&mut pressed, &["sw.A".into(), "sw.B".into()]);
        for net in nets.iter().chain(&pressed) {
            if net.contains("uno.5V") && net.contains("uno.3V3") {
                return Err("Voltage mismatch between uno.5V and uno.3V3".into());
            }
            if ["uno.GND", "uno.5V", "uno.3V3", "uno.D13"]
                .iter()
                .filter(|p| net.contains(**p))
                .count()
                > 1
            {
                return Err(format!(
                    "Conflicting drivers on {}",
                    net.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        if !nets
            .iter()
            .any(|n| n.contains("uno.D2") && n.contains("sw.A") && n.contains("r2.2"))
            || !connected(&nets, "uno.5V", "r2.1")
        {
            return Err("D2 needs sw.A and R2.2 with R2.1 at 5V (floating or miswired)".into());
        }
        for [a, b] in example().wires {
            if !connected(&nets, &a, &b) {
                return Err(format!("Connect {a} to {b}"));
            }
        }
        if nets != example().nets() {
            return Err("Extra connection bypasses the supported circuit".into());
        }
        TIMES
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let state = if i % 2 == 0 { &nets } else { &pressed };
                let weak = connected(state, "uno.D2", "r2.2") && connected(state, "r2.1", "uno.5V");
                let ground = connected(state, "uno.D2", "uno.GND");
                let high = settle(None, |old| {
                    if ground {
                        Some(false)
                    } else if weak {
                        Some(true)
                    } else {
                        old
                    }
                })?
                .ok_or("D2 floating")?;
                Ok((t, high))
            })
            .collect()
    }
}

fn connected(nets: &Nets, a: &str, b: &str) -> bool {
    nets.iter().any(|n| n.contains(a) && n.contains(b))
}

// Resolve one instant before advancing virtual time. A loop cannot consume
// the event budget forever even if a driver inverts its own input.
fn settle<T: PartialEq + Copy>(mut state: T, update: impl Fn(T) -> T) -> Result<T, Error> {
    for _ in 0..16 {
        let next = update(state);
        if state == next {
            return Ok(state);
        }
        state = next;
    }
    Err("zero-time oscillation")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub samples: Vec<(u64, u8, u8, u8, u8)>,
    end_exclusive: u64,
}

impl Capture {
    pub fn evaluate(&self, schedule: &[(u64, bool)]) -> Result<(Trace, Value), Error> {
        let mut events = Vec::new();
        let mut inputs = Vec::new();
        let mut prev = None;
        let mut bad = None;
        for &(t, input, drive, high, output) in &self.samples {
            if [input, drive, high, output].into_iter().any(|b| b > 1)
                || t >= self.end_exclusive
                || prev.map_or(t != 0, |last| last >= t)
            {
                return Err("invalid button capture");
            }
            prev = Some(t);
            if drive != 0 {
                bad.get_or_insert(("conflicting_D2_direction", t));
            }
            if inputs
                .last()
                .is_none_or(|&(_, level)| level != (input != 0))
            {
                inputs.push((t, input != 0));
            }
            if events
                .last()
                .is_none_or(|e: &Event| e.high != (high != 0) || e.output != Some(output != 0))
            {
                events.push(Event {
                    cycle: t,
                    output: Some(output != 0),
                    high: high != 0,
                });
            }
        }
        let truncated = self.end_exclusive != END
            || events.is_empty()
            || self.samples.len() > crate::MAX_EVENTS;
        let mut latency = vec![];
        let mut verdict = "pass";
        let mut reason = "button_followed";
        let mut fault = None;
        if truncated {
            (verdict, reason) = ("inconclusive", "incomplete_trace");
        } else if let Some((why, t)) = bad {
            (verdict, reason, fault) = ("inconclusive", why, Some(t));
        } else if inputs.len() != schedule.len()
            || inputs
                .iter()
                .zip(schedule)
                .any(|(&(t, v), &(at, expected))| v != expected || !(at..=at + 4).contains(&t))
        {
            (verdict, reason) = ("inconclusive", "D2_stimulus_mismatch");
        } else {
            // From 100 ms onward D13 must be driven, start low and make
            // exactly one matching transition within 1 ms of each D2 edge.
            let start = CLOCK / 10;
            let pos = events.partition_point(|e| e.cycle <= start);
            let initial = events[pos - 1];
            if initial.output != Some(true) || initial.high {
                fault = Some(start);
            } else {
                let mut edges = events[pos..].iter();
                for &(when, level) in inputs.iter().skip(1) {
                    match edges.next() {
                        Some(e)
                            if e.output == Some(true)
                                && e.high != level
                                && (when..=when + LIMIT).contains(&e.cycle) =>
                        {
                            latency.push(e.cycle - when);
                        }
                        other => {
                            fault = Some(other.map_or(when + LIMIT, |e| e.cycle.min(when + LIMIT)));
                            break;
                        }
                    }
                }
                if fault.is_none() {
                    fault = edges.next().map(|e| e.cycle);
                }
            }
            if fault.is_some() {
                (verdict, reason) = ("fail", "D13_response");
            }
        }
        let summary = json!({"schema":1,"pin":"D13/PB5","input":"D2/PD2","clock_hz":CLOCK,
            "verdict":verdict,"reason":reason,"first_violation_cycle":fault,"response_cycles":latency,
            "max_response_cycles":LIMIT,"input_changes":inputs.iter().take(5).collect::<Vec<_>>(),
            "omitted_input_changes":inputs.len().saturating_sub(5),"led":"qualitative"});
        Ok((
            Trace {
                events,
                end_exclusive: self.end_exclusive,
                truncated,
            },
            summary,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kit_and_order() {
        let mut g = example();
        g.normalize().unwrap();
        let mut other = g.clone();
        other.wires.reverse();
        for w in &mut other.wires {
            w.reverse();
        }
        other.layout.insert("led".into(), [0, 0]);
        other.normalize().unwrap();
        assert_eq!(
            other.describe()["connectivity_sha256"],
            g.describe()["connectivity_sha256"]
        );
        assert_eq!(other.schedule().unwrap(), g.schedule().unwrap());
        assert_eq!(
            g.schedule()
                .unwrap()
                .iter()
                .map(|s| s.1)
                .collect::<Vec<_>>(),
            [true, false, true, false, true]
        );
    }
    #[test]
    fn reject_faults() {
        let g = Graph::empty();
        assert!(g.schedule().unwrap_err().contains("floating"));
        assert!(g.toggle(["uno.D99".into(), "led.A".into()]).is_err());
        for (a, b, err) in [("5V", "3V3", "Voltage"), ("D13", "GND", "Conflicting")] {
            let bad = g.toggle([format!("uno.{a}"), format!("uno.{b}")]).unwrap();
            assert!(bad.schedule().unwrap_err().contains(err));
        }
        assert!(settle(false, |q| !q).is_err());
    }
}
