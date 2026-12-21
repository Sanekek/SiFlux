//! Standalone modified nodal analysis. All calculations use V, A, s, Ω, F and H.
//! Input is the bounded editor graph, never executable netlist text.
pub(crate) mod adc;
use super::*;
use std::time::{Duration, Instant};

pub const MODEL: &str = "SiFlux MNA 1";
const LIMIT: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Closed(bool),
    Wiper(f64),
    Light(f64),
    Drive(Drive),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    Floating,
    Low,
    High,
    PullUp,
    Pulse,
}

#[derive(Clone, Copy, Debug)]
pub enum Analysis {
    Dc,
    Transient { seconds: f64, steps: usize },
}

pub struct Trace {
    pub supply_v: f64,
    pub identity: String,
    pub analysis: Analysis,
    pub controls: BTreeMap<String, Setting>,
    pub nets: Vec<Vec<String>>,
    pub branches: Vec<String>,
    pub samples: Vec<Sample>,
    pub tripped: BTreeMap<String, f64>,
}

pub struct Sample {
    pub seconds: f64,
    pub volts: Vec<f64>,
    pub amps: Vec<f64>,
}

#[derive(Clone, Copy)]
enum Model {
    Source(f64, usize),
    Resistance(f64),
    Capacitor(f64),
    Inductor(f64),
    Diode(f64),
    Fuse(f64),
    Bias(f64, f64),
    Pulse(f64),
    Open,
}

struct Branch {
    name: String,
    a: usize,
    b: usize,
    model: Model,
    on: bool,
    previous: f64,
}

impl Branch {
    // Linearized branch law I = g * (Va - Vb) + offset for this iteration.
    fn law(&self, dt: Option<f64>) -> (f64, f64) {
        match self.model {
            Model::Source(..) | Model::Open => (0., 0.),
            Model::Resistance(r) => (1. / r, 0.),
            Model::Pulse(v) => (0.04, if self.on { -v / 25. } else { 0. }),
            Model::Bias(v, r) => (1. / r, -v / r),
            Model::Capacitor(c) => {
                let g = dt.map_or(0., |t| c / t);
                (g, -g * self.previous)
            }
            Model::Inductor(l) => {
                let r = dt.map_or(0., |t| l / t);
                let g = 1. / (r + 0.01);
                (g, g * r * self.previous)
            }
            Model::Diode(knee) if self.on => (0.1, -0.1 * knee),
            Model::Diode(_) => (1e-10, 0.),
            Model::Fuse(_) => (100., 0.),
        }
    }
}

struct Circuit {
    nodes: BTreeMap<String, usize>,
    parts: Vec<Branch>,
    size: usize,
    net_count: usize,
}

impl Circuit {
    fn add(&mut self, name: &str, a: usize, b: usize, model: Model) {
        self.parts.push(Branch { name: name.into(), a, b, model, on: false, previous: 0. });
    }

    fn source(&mut self, name: &str, a: usize, b: usize, volts: f64) -> Result<(), String> {
        if a == b {
            return Err(format!("Shorted voltage source {name}"));
        }
        self.add(name, a, b, Model::Source(volts, self.size));
        self.size += 1;
        Ok(())
    }

    fn build(graph: &Design, nets: &[Vec<String>], settings: &BTreeMap<String, Setting>) -> Result<Self, String> {
        let nodes = nets.iter().enumerate().flat_map(|(i, net)| net.iter().map(move |p| (p.clone(), i))).collect();
        let mut c = Self { nodes, parts: vec![], size: nets.len(), net_count: nets.len() };
        let mut unused = settings.clone();
        for (rail, v) in [("uno.5V", 5.), ("uno.3V3", 3.3)] {
            if let Some(&node) = c.nodes.get(rail) {
                c.source(rail, node, 0, v)?;
            }
        }
        let kind = graph.parts.get("uno").map(String::as_str).unwrap_or(UNO);
        let high = if low_voltage(kind) { 3.3 } else { 5. };
        for pin in labels(kind).iter().filter(|p| p.starts_with(['A', 'D']) || p.starts_with("GPIO")) {
            let name = format!("uno.{pin}");
            if let Some(&node) = c.nodes.get(&name) {
                let model = match unused.remove(&name) {
                    None | Some(Setting::Drive(Drive::Floating)) => Model::Open,
                    _ if analog_only(kind, &name) => {
                        return Err(format!("{name} is analog-only and cannot be driven"));
                    }
                    Some(Setting::Drive(Drive::Pulse)) => Model::Pulse(high),
                    Some(Setting::Drive(Drive::Low)) => Model::Bias(0., 25.),
                    Some(Setting::Drive(Drive::High)) => Model::Bias(high, 25.),
                    Some(Setting::Drive(Drive::PullUp)) => Model::Bias(high, 30000.),
                    _ => return Err(format!("Invalid pin drive for {name}")),
                };
                c.add(&name, node, 0, model);
            }
        }
        for (id, part) in &graph.parts {
            let (kind, default) = component(part);
            if id == "uno" {
                continue;
            }
            let labels = PARTS.iter().find(|p| p.0 == kind).ok_or("Unknown component")?.1;
            let pin = |label: &str| {
                let name = format!("{id}.{label}");
                c.nodes.get(&name).copied().ok_or_else(|| format!("Connect {name} before analysis"))
            };
            let a = pin(labels[0])?;
            if labels.len() == 1 {
                continue;
            }
            let b = pin(labels[1])?;
            let value = graph.properties.get(id).or(default.as_ref());
            let setting = unused.remove(id);
            let model = match (kind, value, setting) {
                ("Battery", Some(Property::Millivolts(mv)), None) => {
                    c.source(id, a, b, *mv as f64 / 1000.)?;
                    continue;
                }
                ("Resistor", Some(Property::Ohms(r)), None) => Model::Resistance(*r as f64),
                ("Capacitor", Some(Property::Picofarads(p)), None) => Model::Capacitor(*p as f64 * 1e-12),
                ("Inductor", Some(Property::Nanohenries(n)), None) => Model::Inductor(*n as f64 * 1e-9),
                ("Fuse", Some(Property::Milliamps(ma)), None) => Model::Fuse(*ma as f64 / 1000.),
                ("Diode", _, None) => Model::Diode(0.7),
                ("LED", Some(Property::Color(color)), None) => Model::Diode(match color {
                    Color::Red => 1.8,
                    Color::Amber => 2.,
                    Color::Green => 2.2,
                    Color::Blue | Color::White => 3.,
                }),
                ("Buzzer", _, None) => Model::Resistance(250.),
                ("Switch" | "Pushbutton", _, None | Some(Setting::Closed(false))) => Model::Open,
                ("Switch" | "Pushbutton", _, Some(Setting::Closed(true))) => Model::Resistance(0.01),
                ("Photoresistor", Some(Property::Ohms(r)), control) => {
                    let Some(Setting::Light(light)) = control.or(Some(Setting::Light(0.5))) else {
                        return Err(format!("Set light for {id}"));
                    };
                    if !(0.0..=1.).contains(&light) {
                        return Err(format!("Invalid light for {id}"));
                    }
                    Model::Resistance(*r as f64 * 10_f64.powf(2. - 4. * light))
                }
                ("Potentiometer", Some(Property::Ohms(r)), control) => {
                    let Some(Setting::Wiper(w)) = control.or(Some(Setting::Wiper(0.5))) else {
                        return Err(format!("Set wiper for {id}"));
                    };
                    if !(0.0..=1.).contains(&w) {
                        return Err(format!("Invalid wiper for {id}"));
                    }
                    let end = pin("2")?;
                    c.add(&format!("{id}.1-W"), a, b, Model::Resistance((*r as f64 * w).max(0.001)));
                    c.add(&format!("{id}.W-2"), b, end, Model::Resistance((*r as f64 * (1. - w)).max(0.001)));
                    continue;
                }
                _ => return Err(format!("Invalid analog value or control for {id}")),
            };
            c.add(id, a, b, model);
        }
        if !unused.is_empty() {
            return Err("Unknown or disconnected analog control".into());
        }
        if c.size > LIMIT {
            return Err(format!("Use at most {LIMIT} nets and voltage sources combined"));
        }
        Ok(c)
    }

    fn solve(&mut self, dt: Option<f64>, deadline: Instant) -> Result<Sample, String> {
        // Index 0 is the reference. The remaining rows are KCL equations
        // followed by one voltage constraint per ideal source.
        let n = self.size;
        for _ in 0..32 {
            if Instant::now() >= deadline {
                return Err("Analog solve exceeded its time limit. Reduce steps or circuit size.".into());
            }
            let mut m = vec![vec![0.; n + 1]; n];
            for p in &self.parts {
                let (a, b) = (p.a, p.b);
                if let Model::Source(v, k) = p.model {
                    m[a][k] += 1.;
                    m[b][k] -= 1.;
                    m[k][a] += 1.;
                    m[k][b] -= 1.;
                    m[k][n] = v;
                } else {
                    let (g, i) = p.law(dt);
                    m[a][a] += g;
                    m[b][b] += g;
                    m[a][b] -= g;
                    m[b][a] -= g;
                    m[a][n] -= i;
                    m[b][n] += i;
                }
            }
            let x = eliminate(m)?;
            let mut changed = false;
            for p in &mut self.parts {
                if let Model::Diode(knee) = p.model {
                    let on = x[p.a] - x[p.b] > knee;
                    changed |= p.on != on;
                    p.on = on;
                }
            }
            if changed {
                continue;
            }
            let mut amps = Vec::with_capacity(self.parts.len());
            for p in &self.parts {
                let (g, i) = p.law(dt);
                let current = match p.model {
                    Model::Source(_, k) => x[k],
                    _ => g * (x[p.a] - x[p.b]) + i,
                };
                if !current.is_finite() {
                    return Err(format!("Non-finite current in {}", p.name));
                }
                amps.push(current);
            }
            // Large time-step ratios can make the companion currents
            // numerically unreliable even if elimination found finite values.
            let mut balance = vec![(0.0, 0.0); n];
            for (p, &amp) in self.parts.iter().zip(&amps) {
                for (node, current) in [(p.a, amp), (p.b, -amp)] {
                    balance[node].0 += current;
                    balance[node].1 += current.abs();
                }
                if let Model::Source(v, _) = p.model
                    && (x[p.a] - x[p.b] - v).abs() > 1e-8 * (1. + v.abs())
                {
                    return Err("Inconsistent source voltages".into());
                }
            }
            if balance.iter().any(|(sum, total)| sum.abs() > 1e-9 + 1e-7 * total) {
                return Err("Current balance failed. Check values or change the time step.".into());
            }
            let mut volts = x;
            volts.truncate(self.net_count);
            return Ok(Sample { seconds: 0., volts, amps });
        }
        Err("Diode states did not converge. Check bias and source connections.".into())
    }

    fn step(
        &mut self,
        dt: Option<f64>,
        seconds: f64,
        tripped: &mut BTreeMap<String, f64>,
        deadline: Instant,
    ) -> Result<Sample, String> {
        loop {
            let mut sample = self.solve(dt, deadline)?;
            let mut trip = false;
            for (p, &i) in self.parts.iter_mut().zip(&sample.amps) {
                if let Model::Fuse(limit) = p.model
                    && i.abs() > limit
                {
                    p.model = Model::Open;
                    tripped.insert(p.name.clone(), seconds);
                    trip = true;
                }
            }
            if trip {
                continue;
            }
            for (p, &i) in self.parts.iter_mut().zip(&sample.amps) {
                p.previous = match p.model {
                    Model::Capacitor(_) => sample.volts[p.a] - sample.volts[p.b],
                    Model::Inductor(_) => i,
                    _ => 0.,
                };
            }
            sample.seconds = seconds;
            return Ok(sample);
        }
    }
}

// Partial pivoting. Fail on a singular network instead of inventing a
// reference for floating inputs or resolving conflicting ideal sources.
fn eliminate(mut m: Vec<Vec<f64>>) -> Result<Vec<f64>, String> {
    let n = m.len();
    for k in 1..n {
        let mut pivot = k;
        for row in k + 1..n {
            if m[row][k].abs() > m[pivot][k].abs() {
                pivot = row;
            }
        }
        if m[pivot][k].abs() < 1e-14 {
            return Err("Floating net or conflicting sources. Check GND, opens and DC paths.".into());
        }
        m.swap(k, pivot);
        let (top, rest) = m.split_at_mut(k + 1);
        let line = &top[k];
        for row in rest {
            if row[k] == 0. {
                continue;
            }
            let scale = row[k] / line[k];
            for j in k + 1..=n {
                row[j] -= line[j] * scale;
            }
        }
    }
    let mut x = vec![0.; n];
    for k in (1..n).rev() {
        let sum: f64 = (k + 1..n).map(|j| m[k][j] * x[j]).sum();
        x[k] = (m[k][n] - sum) / m[k][k];
        if !x[k].is_finite() {
            return Err("Non-finite analog result".into());
        }
    }
    Ok(x)
}

pub fn analyze(bytes: &[u8], settings: &BTreeMap<String, Setting>, analysis: Analysis) -> Result<Trace, String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let (steps, dt) = match analysis {
        Analysis::Dc => (1, None),
        Analysis::Transient { seconds, steps }
            if (1..=2048).contains(&steps) && (1e-9..=60.).contains(&seconds) =>
        {
            (steps, Some(seconds / steps as f64))
        }
        _ => return Err("Use 1–2048 steps over 1 ns to 60 s".into()),
    };
    if bytes.len() > super::MAX_CIRCUIT || settings.keys().any(|s| s.len() > super::MAX_ID + 16) {
        return Err("Analog input exceeds limits".into());
    }
    let mut graph: Design = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut report = graph.validate().map_err(|e| e.to_string())?;
    let mut nets: Vec<Vec<String>> = serde_json::from_value(report["nets"].take()).map_err(|e| e.to_string())?;
    // An isolated battery circuit has no absolute potential. Use its
    // first negative terminal only if there are no attached Uno pins.
    let reference = if nets.iter().flatten().any(|p| p.starts_with("uno.")) {
        "uno.GND".to_owned()
    } else {
        graph
            .parts
            .iter()
            .find_map(|(id, kind)| (kind == "Battery").then(|| format!("{id}.-")))
            .ok_or("Connect a Ground symbol or Uno GND")?
    };
    let reference =
        nets.iter().position(|net| net.contains(&reference)).ok_or("Connect a Ground symbol or Uno GND")?;
    nets.swap(0, reference);
    let mut circuit = Circuit::build(&graph, &nets, settings)?;
    if circuit.parts.is_empty() {
        return Err("Add a source or a component to analyze".into());
    }
    let mut trace = Trace {
        supply_v: if low_voltage(&graph.parts["uno"]) { 3.3 } else { 5. },
        analysis,
        controls: settings.clone(),
        identity: report["connectivity_sha256"].as_str().ok_or("Missing graph identity")?.to_owned(),
        nets,
        branches: circuit.parts.iter().map(|p| p.name.clone()).collect(),
        samples: Vec::with_capacity(steps),
        tripped: BTreeMap::new(),
    };
    if circuit.parts.iter().any(|p| matches!(p.model, Model::Pulse(_))) && (dt.is_none() || steps < 4) {
        return Err("Pulse requires a transient with at least four steps".into());
    }
    for step in 1..=steps {
        for part in &mut circuit.parts {
            if matches!(part.model, Model::Pulse(_)) {
                part.on = step > steps / 4 && step <= steps * 3 / 4;
            }
        }
        trace.samples.push(circuit.step(
            dt,
            step as f64 * dt.unwrap_or_default(),
            &mut trace.tripped,
            deadline,
        )?);
    }
    Ok(trace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Analysis::*;

    fn graph(parts: Value, wires: Value, values: Value) -> Value {
        let mut g = json!({"version":2,"parts":parts,"wires":wires,"properties":values,"layout":{}});
        g["parts"]["uno"] = json!(UNO);
        for id in g["parts"].clone().as_object().unwrap().keys() {
            g["layout"][id] = json!([0, 0]);
        }
        g
    }
    fn run(g: &Value, controls: &[(&str, Setting)], mode: Analysis) -> Result<Trace, String> {
        let settings = controls.iter().map(|(id, v)| (id.to_string(), *v)).collect();
        analyze(g.to_string().as_bytes(), &settings, mode)
    }
    fn volts(t: &Trace, pin: &str) -> f64 {
        let n = t.nets.iter().position(|net| net.iter().any(|p| p == pin)).unwrap();
        t.samples.last().unwrap().volts[n]
    }
    fn amps(t: &Trace, id: &str) -> f64 {
        t.samples.last().unwrap().amps[t.branches.iter().position(|p| p == id).unwrap()]
    }
    fn close(v: f64, expected: f64, tolerance: f64) {
        assert!((v - expected).abs() < tolerance, "{v} vs {expected}");
    }

    #[test]
    fn divider_and_sensor_controls() {
        let mut g = graph(
            json!({"r":"Resistor","s":"Photoresistor","g":"Ground","j":"Junction"}),
            json!([["uno.5V", "r.1"], ["r.2", "j.J"], ["j.J", "uno.A0"], ["j.J", "s.1"], ["s.2", "g.GND"]]),
            json!({"r":{"ohms":10000}}),
        );
        let t = run(&g, &[], Dc).unwrap();
        close(volts(&t, "uno.A0"), 2.5, 1e-9);
        close(amps(&t, "r"), 0.00025, 1e-12);
        for (light, v) in [(0., 500. / 101.), (1., 5. / 101.)] {
            close(volts(&run(&g, &[("s", Setting::Light(light))], Dc).unwrap(), "uno.A0"), v, 1e-8);
        }
        g["wires"].as_array_mut().unwrap().reverse();
        assert_eq!(run(&g, &[], Dc).unwrap().identity, t.identity);
        let pot = graph(
            json!({"w":"Potentiometer"}),
            json!([["w.1", "uno.GND"], ["w.W", "uno.A3"], ["w.2", "uno.3V3"]]),
            json!({}),
        );
        close(volts(&run(&pot, &[("w", Setting::Wiper(0.25))], Dc).unwrap(), "uno.A3"), 0.825, 1e-9);
        for v in [-0.1, 1.1, f64::NAN] {
            assert!(run(&pot, &[("w", Setting::Wiper(v))], Dc).is_err());
        }
    }

    #[test]
    fn esp_standalone_dividers_use_3v3_adc_gpio_and_digital_drives() {
        for board in crate::boards::BOARDS {
            let Some(pin) = crate::design::esp_adc_pin(board.id, crate::design::EspAdc { unit: 1, channel: 0 })
            else {
                continue;
            };
            let kind = crate::design::wiring_kind(board.id).unwrap();
            let signal = format!("uno.GPIO{pin}");
            let mut pot = graph(
                json!({"RV1":"Potentiometer"}),
                json!([["uno.3V3", "RV1.2"], ["RV1.1", "uno.GND"], ["RV1.W", signal]]),
                json!({"RV1":{"ohms":10000}}),
            );
            pot["parts"]["uno"] = json!(kind);
            for (wiper, expected) in [(0., 0.), (0.5, 1.65), (1., 3.3)] {
                let t = run(&pot, &[("RV1", Setting::Wiper(wiper))], Dc).unwrap();
                assert_eq!(t.supply_v, 3.3, "{}", board.id);
                close(volts(&t, &signal), expected, 1e-4);
            }
            let mut photo = graph(
                json!({"LDR1":"Photoresistor","R1":"Resistor"}),
                json!([["uno.3V3", "R1.1"], ["R1.2", "LDR1.1"], ["LDR1.1", signal], ["LDR1.2", "uno.GND"]]),
                json!({"LDR1":{"ohms":10000},"R1":{"ohms":10000}}),
            );
            photo["parts"]["uno"] = json!(kind);
            let mut previous = f64::INFINITY;
            for (light, ldr) in [(0., 1_000_000.), (0.5, 10_000.), (1., 100.)] {
                let t = run(&photo, &[("LDR1", Setting::Light(light))], Dc).unwrap();
                let voltage = volts(&t, &signal);
                close(voltage, 3.3 * ldr / (10000. + ldr), 1e-8);
                assert!(voltage < previous, "{} brighter light lowered {voltage} below {previous}", board.id);
                previous = voltage;
            }
            let mut over = graph(
                json!({"b":"Battery"}),
                json!([[signal, "b.+"], ["b.-", "uno.GND"]]),
                json!({"b":{"millivolts":6000}}),
            );
            over["parts"]["uno"] = json!(kind);
            close(volts(&run(&over, &[], Dc).unwrap(), &signal), 6., 1e-9);
        }
        let mut driven = graph(
            json!({"r":"Resistor"}),
            json!([["uno.GPIO4", "r.1"], ["r.2", "uno.GND"]]),
            json!({"r":{"ohms":1000}}),
        );
        driven["parts"]["uno"] = json!("ESP esp32");
        for (setting, expected) in [
            (Drive::Floating, 0.),
            (Drive::Low, 0.),
            (Drive::High, 3.3 * 1000. / 1025.),
            (Drive::PullUp, 3.3 * 1000. / 31000.),
        ] {
            close(
                volts(&run(&driven, &[("uno.GPIO4", Setting::Drive(setting))], Dc).unwrap(), "uno.GPIO4"),
                expected,
                1e-9,
            );
        }
    }

    #[test]
    fn rc_and_rl_at_one_time_constant_converge_with_halved_step() {
        for (kind, property, seconds) in [
            ("Capacitor", json!({"picofarads":1000000}), 0.001),
            ("Inductor", json!({"nanohenries":10000000}), 0.01 / 1000.01),
        ] {
            let g = graph(
                json!({"r":"Resistor","x":kind}),
                json!([["uno.5V", "r.1"], ["r.2", "x.1"], ["x.2", "uno.GND"]]),
                json!({"r":{"ohms":1000},"x":property}),
            );
            let mut error = 0.01;
            for steps in [128, 256] {
                let t = run(&g, &[], Transient { seconds, steps }).unwrap();
                assert_eq!(t.samples.len(), steps);
                let ratio = if kind == "Capacitor" { volts(&t, "x.1") / 5. } else { amps(&t, "x") * 1000.01 / 5. };
                let next = (ratio / (1. - (-1_f64).exp()) - 1.).abs();
                assert!(next < error, "{kind} error {next}");
                error = next;
            }
            let dc = run(&g, &[], Dc).unwrap();
            close(amps(&dc, "x"), if kind == "Capacitor" { 0. } else { 5. / 1000.01 }, 1e-9);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires explicitly approved ngspice 47-1 and Python 3"]
    fn ngspice_reference() {
        let output = std::process::Command::new("/usr/bin/unshare")
            .args(["-Urnpf", "--kill-child=KILL", "/usr/bin/python3", "-I", "tests/spice.py"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let reference: Value = serde_json::from_slice(&output.stdout).unwrap();
        eprintln!("{reference}");
        let check = |key: &str, v: f64, target: f64, limit: f64| {
            let spice = reference[key].as_f64().unwrap();
            eprintln!("{key} SiFlux {v:.10} ngspice {spice:.10}");
            for (a, b) in [(spice, target), (v, target), (v, spice)] {
                assert!((a / b - 1.).abs() < limit);
            }
        };
        for (kind, property, tau, key) in [
            ("Resistor", json!({"ohms":1000}), 0., "divider"),
            ("Capacitor", json!({"picofarads":1000000}), 0.001, "rc"),
            ("Inductor", json!({"nanohenries":10000000}), 0.01 / 1000.01, "rl"),
        ] {
            let g = graph(
                json!({"r":"Resistor","x":kind}),
                json!([["uno.5V", "r.1"], ["r.2", "x.1"], ["x.2", "uno.GND"]]),
                json!({"r":{"ohms":1000},"x":property}),
            );
            if key == "divider" {
                check(key, volts(&run(&g, &[], Dc).unwrap(), "x.1"), 2.5, 0.001);
                continue;
            }
            for steps in [128, 256] {
                let t = run(&g, &[], Transient { seconds: tau, steps }).unwrap();
                let (value, scale) =
                    if key == "rc" { (volts(&t, "x.1"), 5.) } else { (amps(&t, "x"), 5. / 1000.01) };
                check(&format!("{key}{steps}"), value, scale * (1. - (-1_f64).exp()), 0.01);
            }
        }
    }

    #[test]
    fn diode_polarity_led_color_and_fuse_latching() {
        let mut g = graph(
            json!({"b":"Battery","d":"Diode","r":"Resistor","f":"Fuse"}),
            json!([["b.-", "uno.GND"], ["b.+", "f.1"], ["f.2", "r.1"], ["r.2", "d.A"], ["d.K", "uno.GND"]]),
            json!({"b":{"millivolts":9000},"r":{"ohms":1000}}),
        );
        let t = run(&g, &[], Dc).unwrap();
        close(amps(&t, "d"), 8.3 / 1010.01, 1e-10);
        close(amps(&t, "b"), -amps(&t, "d"), 1e-10);
        g["parts"]["d"] = json!("LED");
        g["properties"]["d"] = json!({"color":"blue"});
        close(amps(&run(&g, &[], Dc).unwrap(), "d"), 6. / 1010.01, 1e-10);
        g["properties"]["f"] = json!({"milliamps":5});
        let t = run(&g, &[], Transient { seconds: 0.1, steps: 100 }).unwrap();
        assert_eq!(t.tripped["f"], 0.001);
        assert!(t.samples.iter().all(|s| s.amps.iter().all(|i| i.abs() < 1e-9)));
        g["wires"][3] = json!(["r.2", "d.K"]);
        g["wires"][4] = json!(["d.A", "uno.GND"]);
        let t = run(&g, &[], Dc).unwrap();
        assert!(t.tripped.is_empty() && amps(&t, "d") < 0.);
    }

    #[test]
    fn manual_pin_drive_pulse_and_contacts() {
        for kind in ["Switch", "Pushbutton"] {
            let g = graph(
                json!({"s":kind,"b":"Buzzer"}),
                json!([["uno.D7", "s.A"], ["s.B", "b.+"], ["b.-", "uno.GND"]]),
                json!({}),
            );
            let mut controls = [("uno.D7", Setting::Drive(Drive::High)), ("s", Setting::Closed(false))];
            close(amps(&run(&g, &controls, Dc).unwrap(), "b"), 0., 1e-12);
            controls[1].1 = Setting::Closed(true);
            close(amps(&run(&g, &controls, Dc).unwrap(), "b"), 5. / 275.01, 1e-10);
            controls[0].1 = Setting::Drive(Drive::Pulse);
            assert!(run(&g, &controls, Dc).is_err());
            let t = run(&g, &controls, Transient { seconds: 0.01, steps: 8 }).unwrap();
            let i = t.branches.iter().position(|p| p == "b").unwrap();
            assert_eq!(
                t.samples.iter().map(|s| s.amps[i] > 0.01).collect::<Vec<_>>(),
                [false, false, true, true, true, true, false, false]
            );
        }
    }

    #[test]
    fn battery_reference_is_local_to_an_isolated_loop() {
        let mut g = graph(
            json!({"b":"Battery","r":"Resistor","led":"LED"}),
            json!([["b.-", "led.K"], ["b.+", "r.1"], ["r.2", "led.A"]]),
            json!({}),
        );
        let t = run(&g, &[], Dc).unwrap();
        close(volts(&t, "b.-"), 0., 1e-10);
        close(amps(&t, "led"), (5. - 1.8) / 340., 1e-10);
        g["wires"].as_array_mut().unwrap().push(json!(["uno.A0", "r.2"]));
        assert!(run(&g, &[], Dc).is_err());
    }

    #[test]
    fn invalid_and_floating_networks_return_no_trace() {
        let mut g = graph(
            json!({"r":"Resistor"}),
            json!([["r.1", "uno.A1"], ["r.2", "uno.D3"], ["uno.GND", "uno.D4"]]),
            json!({}),
        );
        assert!(run(&g, &[], Dc).is_err());
        g["wires"] = json!([["r.1", "uno.5V"], ["r.2", "uno.GND"], ["uno.5V", "uno.3V3"]]);
        assert!(run(&g, &[], Dc).is_err());
        g["wires"] = json!([["r.1", "uno.GND"]]);
        assert!(run(&g, &[], Dc).is_err());
        g["wires"] = json!([["r.1", "uno.GND"], ["r.2", "uno.5V"]]);
        for (seconds, steps) in [(1., 0), (1., 2049), (f64::NAN, 1), (100., 1)] {
            assert!(run(&g, &[], Transient { seconds, steps }).is_err());
        }
        assert!(run(&g, &[("bogus", Setting::Closed(true))], Dc).is_err());
        assert!(analyze(&vec![0; 65537], &BTreeMap::new(), Dc).is_err());
    }
}
