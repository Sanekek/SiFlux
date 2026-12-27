//! Voltages and currents after power-on, or around a pulse from a pin.
use super::*;
use embedded_lab::desktop::analog::{Analysis, Trace, analyze, quantity};

pub(super) struct Plot {
    pub pulses: BTreeSet<String>,
    milliseconds: f64,
    steps: usize,
    job: Job<Trace>,
    /// The sample to read, or the last one.
    cursor: Option<usize>,
    probe: Option<Probe>,
}

/// What the line shows. Names survive an edit, while numbers would not.
#[derive(Clone, Debug, PartialEq)]
enum Probe {
    /// The voltage of a pin or terminal.
    Volts(String),
    Amps(String),
}

impl Default for Plot {
    fn default() -> Self {
        Self {
            pulses: BTreeSet::new(),
            milliseconds: 10.,
            steps: 512,
            job: Job::default(),
            cursor: None,
            probe: None,
        }
    }
}

impl Probe {
    fn title(&self, info: &Value) -> String {
        match self {
            Self::Volts(pin) => format!("Voltage of {}", title(info, pin)),
            Self::Amps(name) => format!("Current of {}", title(info, name)),
        }
    }

    fn unit(&self) -> &'static str {
        if matches!(self, Self::Volts(_)) { "V" } else { "A" }
    }

    fn values(&self, trace: &Trace) -> Option<Vec<f64>> {
        Some(match self {
            Self::Volts(pin) => {
                let net = trace.nets.iter().position(|net| net.contains(pin))?;
                trace.samples.iter().map(|sample| sample.volts[net]).collect()
            }
            Self::Amps(name) => {
                let branch = trace.branches.iter().position(|branch| branch == name)?;
                trace.samples.iter().map(|sample| sample.amps[branch]).collect()
            }
        })
    }

    /// Everything this trace can show. Pins stand for the points they are wired to.
    fn all(trace: &Trace) -> Vec<Self> {
        let point = |net: &Vec<String>| net.iter().find(|pin| pin.starts_with("uno.")).or(net.first()).cloned();
        let volts = trace.nets.iter().skip(1).filter_map(point).map(Self::Volts);
        volts.chain(trace.branches.iter().cloned().map(Self::Amps)).collect()
    }

    /// An analog input tells most, then any other signal.
    fn first(trace: &Trace) -> Option<Self> {
        let all = Self::all(trace);
        let signal = |probe: &&Self, starts: &[&str]| matches!(probe, Self::Volts(pin) if starts.iter().any(|start| pin.starts_with(start)));
        let best = all.iter().find(|probe| signal(probe, &["uno.A", "uno.GPIO"]));
        best.or_else(|| all.iter().find(|probe| signal(probe, &["uno.D"]))).or(all.first()).cloned()
    }
}

impl Plot {
    pub fn restart(&mut self) {
        self.job.restart();
    }

    pub fn set_pulse(&mut self, pin: &str, on: bool) {
        let changed = if on { self.pulses.insert(pin.to_owned()) } else { self.pulses.remove(pin) };
        if changed {
            self.restart();
        }
    }

    pub fn calculate(&mut self, ctx: &Context, graph: &Value, states: &Settings) {
        self.pulses.retain(|pin| states.contains_key(pin));
        let (pulses, milliseconds, steps) = (&self.pulses, self.milliseconds, self.steps);
        self.job.poll(ctx, || {
            let graph = graph.to_string();
            let mut settings = states.clone();
            settings.extend(pulses.iter().map(|pin| (pin.clone(), Setting::Drive(Drive::Pulse))));
            let analysis = Analysis::Transient { seconds: milliseconds / 1000., steps };
            move || analyze(graph.as_bytes(), &settings, analysis)
        });
    }

    fn sample(&self) -> Option<(&Trace, usize)> {
        let trace = self.job.value()?;
        let last = trace.samples.len() - 1;
        Some((trace, self.cursor.map_or(last, |cursor| cursor.min(last))))
    }

    /// The current of a part at the selected time.
    pub fn amps(&self, name: &str) -> Option<f64> {
        let (trace, at) = self.sample()?;
        let branch = trace.branches.iter().position(|branch| branch == name)?;
        Some(trace.samples[at].amps[branch])
    }

    pub fn blown(&self, id: &str) -> bool {
        self.sample().is_some_and(|(trace, at)| {
            trace.tripped.get(id).is_some_and(|seconds| *seconds <= trace.samples[at].seconds)
        })
    }

    pub fn show(&mut self, ui: &mut Ui, info: &Value) {
        let probes = self.job.value().map(Probe::all).unwrap_or_default();
        if let Some(trace) = self.job.value()
            && self.probe.as_ref().is_none_or(|probe| probe.values(trace).is_none())
        {
            self.probe = Probe::first(trace);
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if let Some(probe) = &mut self.probe {
                let list = ComboBox::from_id_salt("probe").width(170.).selected_text(probe.title(info));
                drop_down(ui, list, |ui| {
                    for option in &probes {
                        if option_row(ui, probe == option, &option.title(info)).clicked() {
                            *probe = option.clone();
                        }
                    }
                });
            }
            let time = DragValue::new(&mut self.milliseconds).speed(0.1).range(0.000001..=60000.);
            changed |= ui.add(time.max_decimals(6).suffix(" ms")).on_hover_text("How long to look").changed();
            let list = ComboBox::from_id_salt("steps").width(100.).selected_text(format!("{} steps", self.steps));
            drop_down(ui, list, |ui| {
                for steps in [128, 256, 512, 1024, 2048] {
                    if option_row(ui, self.steps == steps, &steps.to_string()).clicked() {
                        changed |= self.steps != steps;
                        self.steps = steps;
                    }
                }
            });
            if let Some((trace, at)) = self.sample()
                && let Some(probe) = &self.probe
                && let Some(values) = probe.values(trace)
            {
                let milliseconds = trace.samples[at].seconds * 1000.;
                ui.monospace(format!("{} at {milliseconds:.3} ms", quantity(values[at], probe.unit())));
                if let Probe::Volts(pin) = probe
                    && let Some((text, tip)) = reading(info, pin, values[at])
                {
                    ui.colored_label(MUTED, format!("reads {text}")).on_hover_text(tip);
                }
                for (id, seconds) in &trace.tripped {
                    if *seconds <= trace.samples[at].seconds {
                        ui.colored_label(AMBER, format!("{id} opened at {:.3} ms", seconds * 1000.));
                    }
                }
            }
        });
        if changed {
            self.cursor = None;
            self.restart();
        }
        match &self.job.result {
            Some(Err(error)) => {
                ui.colored_label(AMBER, error);
            }
            None => {
                ui.colored_label(MUTED, "Calculating…");
            }
            Some(Ok(_)) => self.line(ui),
        }
    }

    fn line(&mut self, ui: &mut Ui) {
        let Some(trace) = self.job.value() else { return };
        let Some((probe, values)) = self.probe.as_ref().and_then(|probe| Some((probe, probe.values(trace)?)))
        else {
            return;
        };
        let count = values.len();
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let size = vec2(ui.available_width(), (ui.available_height() - 2.).max(56.));
        let (area, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(area, 2., PAPER);
        let rect = area.shrink2(vec2(8., 14.));
        let x = |at: usize| rect.left() + rect.width() * at as f32 / (count - 1).max(1) as f32;
        if let Some(at) = response.interact_pointer_pos() {
            let share = ((at.x - rect.left()) / rect.width()).clamp(0., 1.);
            self.cursor = Some((share * (count - 1) as f32).round() as usize);
        }
        for part in 0..=4 {
            p.hline(rect.x_range(), rect.top() + rect.height() * part as f32 / 4., SEP);
        }
        let points = values.iter().enumerate().map(|(at, value)| {
            let share = if high - low < 1e-12 { 0.5 } else { (value - low) / (high - low) };
            pos2(x(at), rect.bottom() - rect.height() * share as f32)
        });
        p.add(Shape::line(points.collect(), Stroke::new(1.7_f32, TEAL)));
        p.vline(x(self.cursor.unwrap_or(count - 1).min(count - 1)), rect.y_range(), Stroke::new(1_f32, GOLD));
        let label = |at, align, value| {
            text(p, at, align, &quantity(value, probe.unit()), 11., MUTED);
        };
        label(rect.left_top() - vec2(0., 1.), Align2::LEFT_BOTTOM, high);
        if high - low >= 1e-12 {
            label(rect.left_bottom() + vec2(0., 1.), Align2::LEFT_TOP, low);
        }
        response.on_hover_text("Drag to read a value. Capacitors and inductors start empty.");
    }
}

/// What `analogRead` gives for a voltage, and what stands behind the number.
pub(super) fn reading(info: &Value, pin: &str, volts: f64) -> Option<(String, String)> {
    let kind = info["graph"]["parts"]["uno"].as_str()?;
    if let Some(gpio) = pin.strip_prefix("uno.GPIO") {
        let board = embedded_lab::desktop::wiring_board(kind)?;
        let cap = embedded_lab::desktop::esp_adc_capability(board, gpio.parse().ok()?)?;
        let code = (volts / 3.3 * 4095.).round().clamp(0., 4095.);
        let warning = cap.warning().map(|warning| format!("{warning}. ")).unwrap_or_default();
        return Some((
            code.to_string(),
            format!(
                "ADC{} channel {}. {warning}An ideal 12-bit value over 0 to 3.3 V. A real one is not calibrated.",
                cap.adc.unit, cap.adc.channel
            ),
        ));
    }
    let range = embedded_lab::desktop::analog_range(kind, pin)?;
    let code = (volts * 1024. / range).floor().clamp(0., 1023.);
    Some((code.to_string(), format!("An ideal 10-bit value over 0 to {range} V.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_cover_the_whole_range_and_name_the_channel() {
        let info = |kind: &str| json!({"graph":{"parts":{"uno":kind}}});
        let code = |kind: &str, pin: &str, volts| reading(&info(kind), pin, volts).map(|(code, _)| code);
        for (volts, expected) in [(0., "0"), (1.65, "2048"), (3.3, "4095"), (-1., "0"), (4., "4095")] {
            assert_eq!(code("ESP esp32", "uno.GPIO36", volts).as_deref(), Some(expected));
        }
        for (volts, expected) in [(0., "0"), (2.5, "512"), (5., "1023"), (-1., "0")] {
            assert_eq!(code("Uno Rev3", "uno.A0", volts).as_deref(), Some(expected));
        }
        let tip = |board: &str, pin: &str| reading(&info(&format!("ESP {board}")), pin, 1.65).unwrap().1;
        for (board, volts, expected) in [
            ("nodemcu", 1.6, "512"),
            ("nodemcu", 3.3, "1023"),
            ("d1-mini", 0.8, "256"),
            ("esp8266", 0.5, "512"),
            ("esp8266", 3.3, "1023"),
        ] {
            assert_eq!(code(&format!("ESP {board}"), "uno.A0", volts).as_deref(), Some(expected), "{board}");
        }
        assert_eq!(code("ESP nodemcu", "uno.GPIO5", 1.65), None);
        assert!(tip("esp8266", "uno.A0").ends_with("over 0 to 1 V."));
        assert!(tip("esp32", "uno.GPIO36").starts_with("ADC1 channel 0. An ideal 12-bit"));
        let restricted = tip("esp32c3", "uno.GPIO5");
        assert!(restricted.starts_with("ADC2 channel 0. Firmware ADC2 restricted by installed driver."));
        // A pin without an ADC reads nothing.
        assert_eq!(code("ESP esp32", "uno.GPIO23", 1.65), None);
        assert_eq!(code("Uno Rev3", "uno.D3", 1.65), None);
        assert_eq!(code("Uno Rev3", "uno.AREF", 1.65), None);
    }
}
