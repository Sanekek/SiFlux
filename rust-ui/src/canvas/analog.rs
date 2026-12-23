//! Explicit standalone analyses. The editor never executes a sketch or a
//! project-supplied netlist, and drops results as soon as the snapshot changes.
use super::*;
use embedded_lab::desktop::{
    Start,
    analog::{self, Analysis, Drive, Setting, Trace},
};
use std::thread::JoinHandle;

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    controls: BTreeMap<String, Setting>,
    milliseconds: f64,
    steps: usize,
    transient: bool,
    pending: bool,
    job: Option<JoinHandle<std::result::Result<Trace, String>>>,
    result: Option<Trace>,
    error: String,
    cursor: usize,
    probe: usize,
}

impl Panel {
    pub fn reset(&mut self) {
        // Retain the one outstanding job until it finishes. No result from
        // this job can be accepted by a newly opened panel.
        *self = Self { job: self.job.take(), pending: true, ..Default::default() };
    }

    fn setup(&mut self, info: &Value) {
        self.steps = 512;
        self.milliseconds = 10.;
        for (id, c) in info["components"].as_object().into_iter().flatten() {
            // An echo is no steady voltage.
            if c["kind"] == "Distance sensor" {
                continue;
            }
            let control = match control::start(c) {
                Some(Start::On(on)) => Setting::Closed(on),
                Some(Start::Level { start, .. }) => Setting::Level(start.into()),
                None => continue,
            };
            self.controls.insert(id.clone(), control);
        }
        let kind = info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        for pin in info["nets"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|net| net.as_array().into_iter().flatten())
            .filter_map(Value::as_str)
        {
            if (pin.starts_with("uno.A") && !embedded_lab::desktop::analog_only(kind, pin))
                || pin.starts_with("uno.D")
                || pin.starts_with("uno.GPIO")
            {
                self.controls.insert(pin.into(), Setting::Drive(Drive::Floating));
            }
        }
        self.pending = true;
    }

    fn start(&mut self, info: &Value, ctx: &Context) {
        let graph = info["graph"].to_string();
        let settings = self.controls.clone();
        let mode = if self.transient {
            Analysis::Transient { seconds: self.milliseconds / 1000., steps: self.steps }
        } else {
            Analysis::Dc
        };
        let ctx = ctx.clone();
        self.pending = false;
        self.result = None;
        self.error.clear();
        match std::thread::Builder::new().name("siflux-analog".into()).spawn(move || {
            let result = analog::analyze(graph.as_bytes(), &settings, mode);
            ctx.request_repaint();
            result
        }) {
            Ok(job) => self.job = Some(job),
            Err(e) => self.error = format!("Could not start analog solver · {e}"),
        }
    }

    fn update(&mut self, info: &Value, ctx: &Context) {
        if self.job.as_ref().is_some_and(|j| j.is_finished())
            && let Some(job) = self.job.take()
        {
            let outcome = job.join().unwrap_or_else(|_| Err("Analog solver stopped unexpectedly".into()));
            if !self.pending {
                match outcome {
                    Ok(trace) if info["connectivity_sha256"] == trace.identity => {
                        self.cursor = trace.samples.len() - 1;
                        if self.probe == 0 || self.probe >= trace.nets.len() + trace.branches.len() {
                            self.probe = trace
                                .nets
                                .iter()
                                .position(|net| {
                                    net.iter().any(|p| p.starts_with("uno.A") || p.starts_with("uno.GPIO"))
                                })
                                .unwrap_or(1.min(trace.nets.len() - 1));
                        }
                        self.result = Some(trace);
                    }
                    Ok(_) => self.error = "Circuit changed. Run again.".into(),
                    Err(e) => self.error = e,
                }
            }
        }
        if self.job.is_none() && self.pending {
            self.start(info, ctx);
        }
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
    }

    fn controls(&mut self, ui: &mut Ui, info: &Value) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= ui.selectable_value(&mut self.transient, false, "DC").changed();
            changed |= ui.selectable_value(&mut self.transient, true, "Transient").changed();
            if self.transient {
                changed |= ui
                    .add(
                        DragValue::new(&mut self.milliseconds)
                            .speed(0.1)
                            .range(0.000001..=60000.)
                            .max_decimals(6)
                            .suffix(" ms"),
                    )
                    .changed();
                ComboBox::from_id_salt("steps")
                    .width(106.)
                    .selected_text(format!("{} steps", self.steps))
                    .show_ui(ui, |ui| {
                        for n in [128, 256, 512, 1024, 2048] {
                            changed |= ui.selectable_value(&mut self.steps, n, n.to_string()).changed();
                        }
                    });
            }
            changed |= ui.button("Run").clicked();
        });
        for (id, setting) in &mut self.controls {
            let component = &info["components"][id];
            ui.push_id(id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(id);
                    match setting {
                        Setting::Level(value) => {
                            let Some(level) = Level::of(component) else { return };
                            let name = match level.name {
                                "Wiper" => "Wiper 1 → 2",
                                name => name,
                            };
                            let slider = Slider::new(value, level.min.into()..=level.max.into())
                                .max_decimals(1)
                                .suffix(level.suffix())
                                .text(name);
                            changed |= ui.add(slider).changed()
                        }
                        Setting::Closed(on) => {
                            let kind = component["kind"].as_str().unwrap_or_default();
                            changed |= ui.checkbox(on, control::states(kind)[1]).changed()
                        }
                        Setting::Drive(d) => {
                            for (value, label) in [
                                (Drive::Floating, "Hi-Z"),
                                (Drive::Low, "LOW"),
                                (Drive::High, "HIGH"),
                                (Drive::PullUp, "Pull-up"),
                                (Drive::Pulse, "Pulse"),
                            ] {
                                if ui.selectable_value(d, value, label).changed() {
                                    changed = true;
                                    if *d == Drive::Pulse {
                                        self.transient = true;
                                    }
                                }
                            }
                        }
                    }
                })
            });
        }
        changed
    }

    pub fn show(&mut self, ui: &Ui, info: &Value) {
        if !self.open {
            return;
        }
        if self.steps == 0 {
            self.setup(info);
        }
        let board = info["graph"]["parts"]["uno"].as_str().and_then(embedded_lab::desktop::wiring_board);
        let mut open = true;
        Window::new("Analog")
            .id(Id::new("analog-window"))
            .open(&mut open)
            .default_width(438.)
            .default_height(570.)
            .min_height(380.)
            .min_width(330.)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                ui.colored_label(MUTED, format!("{} · standalone · no firmware", analog::MODEL));
                if self.controls(ui, info) {
                    self.pending = true;
                    self.result = None;
                    self.error.clear();
                }
                self.update(info, ui.ctx());
                ui.separator();
                if !self.error.is_empty() {
                    ui.colored_label(GOLD, &self.error);
                }
                if self.job.is_some() {
                    ui.label("Solving…");
                }
                if let Some(trace) = &self.result {
                    ui.push_id("analog-results", |ui| {
                        measurements(ui, trace, &mut self.cursor, &mut self.probe, board)
                    });
                }
            });
        self.open = open;
    }

    /// How a part looks at the selected time, once the analysis is open.
    pub fn state(&self, id: &str, component: &Value) -> Option<symbol::State> {
        if !self.open {
            return None;
        }
        let mut state = symbol::State::default();
        match self.controls.get(id) {
            Some(Setting::Closed(on)) => state.lit = *on,
            Some(Setting::Level(level)) => {
                state.setting = Level::of(component).map(|range| range.share(*level));
            }
            _ => (),
        }
        let Some(trace) = &self.result else { return Some(state) };
        let sample = &trace.samples[self.cursor];
        let active = |name: &str| {
            let branch = trace.branches.iter().position(|branch| branch == name);
            branch.is_some_and(|i| embedded_lab::desktop::part_active(component, sample.amps[i]))
        };
        state.lit |= active(id) || trace.tripped.get(id).is_some_and(|time| *time <= sample.seconds);
        state.colors = ["R", "G", "B"].map(|color| active(&format!("{id}.{color}")));
        Some(state)
    }
}

fn ideal_esp_code(v: f64) -> u32 {
    ((v / 3.3) * 4095.).round().clamp(0., 4095.) as u32
}

fn esp_gpio_note(net: &[String], board: Option<&str>, v: f64) -> Option<String> {
    let board = board?;
    let mut adc = vec![];
    for pin in net {
        let Some(n) = pin.strip_prefix("uno.GPIO").and_then(|n| n.parse::<u8>().ok()) else {
            continue;
        };
        if let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, n) {
            let mut note = format!("GPIO{n} ADC{} ch{}", cap.adc.unit, cap.adc.channel);
            if let Some(warning) = cap.warning() {
                note.push_str(&format!(" · {warning}"));
            }
            adc.push(note);
        }
    }
    if adc.is_empty() {
        return None;
    }
    if !(0.0..=3.3).contains(&v) {
        return Some(format!("  {} · outside 0–3.3 V", adc.join(", ")));
    }
    Some(format!("  {} · ideal 12-bit {} / 4095", adc.join(", "), ideal_esp_code(v)))
}

fn measurements(ui: &mut Ui, t: &Trace, cursor: &mut usize, probe: &mut usize, board: Option<&str>) {
    let count = t.samples.len();
    if count > 1 {
        let is_v = *probe < t.nets.len();
        let name = if is_v { &t.nets[*probe][0] } else { &t.branches[*probe - t.nets.len()] };
        let unit = if is_v { "V" } else { "mA" };
        let values: Vec<_> = t
            .samples
            .iter()
            .map(|s| if is_v { s.volts[*probe] } else { s.amps[*probe - t.nets.len()] * 1000. })
            .collect();
        let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), 104.), Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(area, 3., PAPER);
        let rect = area.shrink(6.);
        let x = |i: usize| rect.left() + rect.width() * i as f32 / (count - 1) as f32;
        if let Some(pt) = response.interact_pointer_pos() {
            *cursor = (((pt.x - rect.left()) / rect.width()).clamp(0., 1.) * (count - 1) as f32).round() as usize;
        }
        for k in 1..4 {
            p.hline(rect.x_range(), rect.top() + rect.height() * k as f32 / 4., SEP);
        }
        let points = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let f = if hi - lo < 1e-12 { 0.5 } else { (v - lo) / (hi - lo) };
                pos2(x(i), rect.bottom() - rect.height() * f as f32)
            })
            .collect();
        p.add(Shape::line(points, Stroke::new(1.7_f32, TEAL)));
        p.vline(x(*cursor), rect.y_range(), Stroke::new(1_f32, GOLD));
        ui.monospace(format!(
            "{name}  {:.6} {unit}   t = {:.6} ms",
            values[*cursor],
            t.samples[*cursor].seconds * 1000.
        ));
        ui.colored_label(MUTED, format!("Range {lo:.5} to {hi:.5} {unit} · drag to inspect"));
    }
    let sample = &t.samples[*cursor];
    for (id, time) in &t.tripped {
        if *time <= sample.seconds {
            ui.colored_label(GOLD, format!("{id} opened at {:.6} ms", time * 1000.));
        }
    }
    ui.heading("Node voltages");
    if !t.nets[0].iter().any(|pin| pin == "uno.GND") {
        ui.colored_label(MUTED, "Isolated circuit · first battery negative is 0 V");
    }
    for (index, net) in t.nets.iter().enumerate() {
        let v = sample.volts[index];
        let mut label = format!("{v:>11.6} V   {}", net.iter().take(3).cloned().collect::<Vec<_>>().join(" · "));
        if net.len() > 3 {
            label += &format!(" +{}", net.len() - 3);
        }
        if net.iter().any(|p| p.starts_with("uno.GPIO")) {
            if let Some(note) = esp_gpio_note(net, board, v) {
                label += &note;
            } else if !(0.0..=3.3).contains(&v) {
                label += "  outside 0–3.3 V";
            }
        } else if net.iter().any(|p| p.starts_with("uno.A") || p.starts_with("uno.D"))
            && !(0.0..=t.supply_v).contains(&v)
        {
            label += &format!("  outside 0–{} V", t.supply_v);
        } else if net.iter().any(|p| p.starts_with("uno.A")) {
            label += &format!("  ADC {} / 1023", (v * 1024. / t.supply_v).floor().min(1023.));
        }
        if ui.selectable_label(index == *probe, label).on_hover_text(net.join(" · ")).clicked() {
            *probe = index;
        }
    }
    ui.heading("Branch currents");
    for (i, id) in t.branches.iter().enumerate() {
        let index = t.nets.len() + i;
        if ui.selectable_label(index == *probe, format!("{:>11.6} mA   {id}", sample.amps[i] * 1000.)).clicked() {
            *probe = index;
        }
    }
    ui.colored_label(
        MUTED,
        "Select a row to plot it. Ideal AVR codes use the board supply (10-bit). ESP estimates are idealized 12-bit codes over 0–3.3 V with endpoint saturation, not a calibrated ADC transfer function. Transients start with zero stored energy.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(pins: &[&str]) -> Vec<String> {
        pins.iter().map(|p| (*p).into()).collect()
    }

    #[test]
    fn ideal_esp_codes_cover_zero_midpoint_full_scale_and_clamp() {
        assert_eq!(ideal_esp_code(0.), 0);
        assert_eq!(ideal_esp_code(1.65), 2048);
        assert_eq!(ideal_esp_code(3.3), 4095);
        assert_eq!(ideal_esp_code(1.0), 1241);
        assert_eq!(ideal_esp_code(-1.0), 0);
        assert_eq!(ideal_esp_code(4.0), 4095);
    }

    #[test]
    fn esp_readout_lists_every_adc_pin_and_rejects_non_adc_or_out_of_range() {
        let single = net(&["uno.GPIO36", "RV1.W"]);
        assert_eq!(
            esp_gpio_note(&single, Some("esp32"), 1.65).unwrap(),
            "  GPIO36 ADC1 ch0 · ideal 12-bit 2048 / 4095"
        );
        let multiple = net(&["uno.GPIO36", "uno.GPIO4"]);
        assert_eq!(
            esp_gpio_note(&multiple, Some("esp32"), 3.3).unwrap(),
            "  GPIO36 ADC1 ch0, GPIO4 ADC2 ch0 · ideal 12-bit 4095 / 4095"
        );
        let non_adc = net(&["uno.GPIO23"]);
        assert_eq!(esp_gpio_note(&non_adc, Some("esp32"), 1.65), None);
        assert_eq!(esp_gpio_note(&non_adc, Some("esp32"), 3.4), None);
        for v in [3.4, -0.1, f64::NAN] {
            assert_eq!(
                esp_gpio_note(&single, Some("esp32"), v).as_deref(),
                Some("  GPIO36 ADC1 ch0 · outside 0–3.3 V")
            );
            assert_eq!(esp_gpio_note(&single, None, v), None);
        }
        let c3 = net(&["uno.GPIO5"]);
        assert_eq!(
            esp_gpio_note(&c3, Some("esp32c3"), 1.65).unwrap(),
            "  GPIO5 ADC2 ch0 · Firmware ADC2 restricted by installed driver · ideal 12-bit 2048 / 4095"
        );
        assert_eq!(
            esp_gpio_note(&c3, Some("esp32c3"), 3.4).unwrap(),
            "  GPIO5 ADC2 ch0 · Firmware ADC2 restricted by installed driver · outside 0–3.3 V"
        );
        assert_eq!(esp_gpio_note(&single, Some("nano"), 1.65), None);
    }
}
