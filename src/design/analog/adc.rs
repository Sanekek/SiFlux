//! AVR and ESP ADC inputs are high impedance. Only the fixed supply rails may be
//! shared with digital I/O. There is no unsampled GPIO-to-ADC feedback.
use super::*;

#[derive(Deserialize, Serialize)]
pub(crate) struct Plan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpios: Vec<u8>,
    pub mask: u16,
    pub reference_mv: u16,
    ids: BTreeSet<String>,
    pub controls: BTreeMap<String, String>,
    nets: Vec<Vec<String>>,
}

impl Plan {
    pub(in crate::design) fn partition(graph: &mut Design, nets: &mut Nets) -> Result<Option<Self>, Issue> {
        let gpios: Vec<_> = graph.esp_adc.iter().copied().collect();
        let selected: BTreeSet<_> = gpios.iter().map(|n| format!("uno.GPIO{n}")).collect();
        for pin in &selected {
            if !nets.iter().any(|net| net.contains(pin)) {
                return Err(Issue::incomplete(
                    vec![pin.clone()],
                    format!("{} is unwired", pin_name(&graph.parts["uno"], pin)),
                    "Connect this pin or turn off ADC mode.",
                ));
            }
        }
        let mut mask = ((1u32 << gpios.len()) - 1) as u16;
        for n in 0..16 {
            if nets.iter().any(|net| net.contains(&format!("uno.A{n}"))) {
                mask |= 1 << n;
            }
        }
        if mask == 0 {
            return Ok(None);
        }
        let mut ids = BTreeSet::new();
        // Follow components through non-supply nets only, bounded by part count.
        loop {
            let before = ids.len();
            for net in nets.iter() {
                if net.iter().any(|p| is_rail(p)) {
                    continue;
                }
                if net.iter().any(|p| p.starts_with("uno.A") || selected.contains(p) || ids.contains(owner(p))) {
                    for p in net {
                        if p.starts_with("uno.D") || (p.starts_with("uno.GPIO") && !selected.contains(p)) {
                            let label = pin_name(&graph.parts["uno"], p);
                            return Err(Issue::warning(
                                vec![p.clone()],
                                format!("{label} cannot share an ADC network"),
                                format!("Separate {label} from the ADC network."),
                            ));
                        }
                        let id = owner(p);
                        let kind = graph.parts.get(id).map(|kind| component(kind).0).unwrap_or_default();
                        let line = p.split_once('.').and_then(|(_, label)| bus_line(kind, label));
                        if let Some(at) = I2C.iter().position(|i2c| Some(*i2c) == line)
                            && let Some(pins) = i2c_pins(&graph.parts["uno"])
                        {
                            return Err(i2c_only(pins, at, p));
                        }
                        if timed(kind) {
                            return Err(Issue::warning(
                                vec![id.to_owned()],
                                format!("{kind} {id} needs digital pins"),
                                "Move it from the analog input to a digital pin.",
                            ));
                        }
                        if id != "uno" {
                            ids.insert(id.to_owned());
                        }
                    }
                }
            }
            if ids.len() == before {
                break;
            }
        }
        let mut controls = BTreeMap::new();
        for id in &ids {
            let kind = graph
                .parts
                .remove(id)
                .ok_or_else(|| Issue::error(vec![id.clone()], format!("Missing ADC component {id}"), ""))?;
            match component(&kind).0 {
                kind if handle(kind).is_some() => {
                    controls.insert(id.clone(), kind.to_owned());
                }
                "Resistor" | "Capacitor" | "Inductor" | "Diode" | "Schottky diode" | "Zener diode"
                | "Junction" | "Battery" | "Fuse" => (),
                other => {
                    return Err(Issue::warning(
                        vec![id.clone()],
                        format!("{other} {id} is not supported in an ADC network"),
                        "Remove it from the ADC network, or inspect it in the Circuit tab.",
                    ));
                }
            }
        }
        let inputs = split_off(nets, |p| p.starts_with("uno.A") || selected.contains(p) || ids.contains(owner(p)));
        if inputs.len() > 24 || controls.len() > 12 {
            return Err(Issue::warning(
                vec![],
                "ADC network exceeds simulator limit",
                "Live ADC supports at most 24 nets and 12 controls.",
            ));
        }
        let reference_mv = if low_voltage(&graph.parts["uno"]) { 3300 } else { 5000 };
        Ok(Some(Self { gpios, reference_mv, mask, ids, controls, nets: inputs }))
    }

    /// The part that sets the voltage of a pin, if only one on it can be adjusted.
    pub fn part(&self, pin: &str) -> Option<&str> {
        let pin = format!("uno.{pin}");
        let net = self.nets.iter().find(|net| net.contains(&pin))?;
        let mut parts = net.iter().map(|p| owner(p)).filter(|id| self.controls.contains_key(*id));
        let first = parts.next()?;
        parts.all(|id| id == first).then_some(first)
    }
}

pub(crate) struct Feed {
    graph: Design,
    circuit: Circuit,
    channels: [Option<usize>; 16],
    tripped: BTreeMap<String, f64>,
    ticks: u64,
    positions: BTreeMap<String, u16>,
}

impl Feed {
    pub fn new(data: &Value, plan: &Plan) -> Result<Self, String> {
        // The caller has validated this exact snapshot and derived the plan.
        let mut graph: Design = serde_json::from_value(data.clone()).map_err(|e| e.to_string())?;
        graph.parts.retain(|id, _| id == "uno" || plan.ids.contains(id));
        let circuit = Circuit::build(&graph, &plan.nets, &BTreeMap::new())?;
        let channels = std::array::from_fn(|i| {
            let key = plan.gpios.get(i).map_or_else(|| format!("uno.A{i}"), |n| format!("uno.GPIO{n}"));
            circuit.nodes.get(&key).copied()
        });
        Ok(Self { graph, circuit, channels, tripped: BTreeMap::new(), ticks: 0, positions: BTreeMap::new() })
    }

    fn adjust(&mut self, plan: &Plan, positions: &BTreeMap<String, u16>) -> Result<(), String> {
        if positions == &self.positions {
            return Ok(());
        }
        let mut settings = BTreeMap::new();
        for (id, &n) in positions {
            let kind = plan.controls.get(id).ok_or("Unknown ADC control")?;
            let setting = match handle(kind) {
                // Tenths of a percent or degree above the lowest level.
                Some(Handle::Level { low, .. }) => Setting::Level(f64::from(low) + f64::from(n) / 10.),
                Some(Handle::Toggle { .. }) if n == 0 || n == 1000 => Setting::Closed(n != 0),
                _ => return Err(format!("Invalid ADC control for {id}")),
            };
            settings.insert(id.clone(), setting);
        }
        let updated = Circuit::build(&self.graph, &plan.nets, &settings)?;
        // Settings only change branch coefficients. Preserve capacitor and
        // inductor history and never reconnect a fuse that has already opened.
        for (old, new) in self.circuit.parts.iter_mut().zip(updated.parts) {
            if old.name != new.name {
                return Err("ADC branch identity changed".into());
            }
            if !self.tripped.contains_key(&old.name) {
                old.model = new.model;
            }
        }
        self.positions.clone_from(positions);
        Ok(())
    }

    pub fn block(&mut self, plan: &Plan, positions: &BTreeMap<String, u16>) -> Result<[u8; 3200], String> {
        self.adjust(plan, positions)?;
        let mut bytes = [0; 3200];
        let deadline = Instant::now() + Duration::from_secs(1);
        for row in bytes.as_chunks_mut::<32>().0 {
            self.ticks += 1;
            let sample =
                self.circuit.step(Some(0.0001), self.ticks as f64 / 10000., &mut self.tripped, deadline)?;
            for (pin, index) in self.channels.iter().enumerate() {
                if let Some(i) = index {
                    let v = sample.volts[*i];
                    let limit = f64::from(plan.reference_mv) / 1000.;
                    if !(-1e-9..=limit + 1e-9).contains(&v) {
                        let label = plan.gpios.get(pin).map_or_else(|| format!("A{pin}"), |n| format!("GPIO{n}"));
                        return Err(format!("{label} outside 0–{limit} V at ADC step {}", self.ticks));
                    }
                    row[pin * 2..pin * 2 + 2].copy_from_slice(&((v * 1000.).round() as u16).to_le_bytes());
                }
            }
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::describe;

    fn plan(g: &Value) -> Plan {
        let report = describe(g.to_string().as_bytes()).unwrap();
        assert_eq!(report["ready"], true, "{}", report["issues"]);
        serde_json::from_value(report["interactive"]["adc"].clone()).unwrap()
    }

    #[test]
    fn controls_preserve_charge_and_cannot_drive_arbitrary_pins() {
        let g: Value = serde_json::from_slice(include_bytes!("../../../fixtures/analog.json")).unwrap();
        let config = plan(&g);
        assert_eq!(config.mask, 1);
        let mut feed = Feed::new(&g, &config).unwrap();
        let first = feed.block(&config, &BTreeMap::new()).unwrap();
        let mv = |bytes: &[u8], i| u16::from_le_bytes([bytes[i * 32], bytes[i * 32 + 1]]);
        assert_eq!(mv(&first, 0usize), 96);
        assert!((2440..2460).contains(&mv(&first, 99usize)));
        let next = feed.block(&config, &BTreeMap::from([("RV1".into(), 750)])).unwrap();
        assert!((2450..2600).contains(&mv(&next, 0usize)));
        assert!(mv(&next, 99usize) > 3700);
        for (key, value) in [("uno.A0", 1), ("RV1", 1001), ("BZ1", 100)] {
            assert!(feed.block(&config, &BTreeMap::from([(key.into(), value)])).is_err());
        }
    }

    #[test]
    fn six_channels_are_distinct_and_in_range() {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[0,0]},"wires":[]});
        for n in 0..6 {
            let id = format!("s{n}");
            g["parts"][&id] = json!("Battery");
            g["properties"][&id] = json!({"millivolts":500+n*800});
            g["layout"][&id] = json!([0, 0]);
            g["wires"]
                .as_array_mut()
                .unwrap()
                .extend([json!([format!("{id}.+"), format!("uno.A{n}")]), json!([format!("{id}.-"), "uno.GND"])]);
        }
        let c = plan(&g);
        assert_eq!(c.mask, 63);
        let bytes = Feed::new(&g, &c).unwrap().block(&c, &BTreeMap::new()).unwrap();
        for (n, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(u16::from_le_bytes(*pair), if n % 16 < 6 { 500 + (n % 16) as u16 * 800 } else { 0 });
        }
        g["properties"]["s4"]["millivolts"] = json!(5001);
        let c = plan(&g);
        assert!(Feed::new(&g, &c).unwrap().block(&c, &BTreeMap::new()).unwrap_err().contains("A4"));
    }

    #[test]
    fn feedback_and_floating_inputs_are_rejected() {
        let mut g = json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor"},"layout":{"uno":[0,0],"r":[0,0]},
            "wires":[["uno.A0","r.1"],["r.2","uno.D3"]]});
        let report = describe(g.to_string().as_bytes()).unwrap();
        assert_eq!(report["ready"], false);
        g["parts"]["r"] = json!("Switch");
        g["wires"] = json!([["uno.A0", "r.A"], ["r.B", "uno.GND"]]);
        let c = plan(&g);
        assert!(Feed::new(&g, &c).unwrap().block(&c, &BTreeMap::new()).unwrap_err().contains("Floating"));
    }
}
