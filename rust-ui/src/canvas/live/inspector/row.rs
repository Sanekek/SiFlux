//! Pin inspector row model, grouping metadata and formatted signal state.
use super::*;

pub(super) struct Row {
    pub(super) group: usize,
    pub(super) pin: String,
    /// What the board prints beside the pin.
    pub(super) name: String,
    pub(super) ends: Vec<String>,
    pub(super) devices: Vec<String>,
    pub(super) number: usize,
    pub(super) mode: String,
    pub(super) detail: String,
    pub(super) title: String,
    pub(super) search: String,
    pub(super) led: Option<Color32>,
    pub(super) kind: String,
}

pub(super) fn part(end: &str) -> &str {
    end.split_once('.').map_or(end, |p| p.0)
}

pub(super) fn describe_part(info: &Value, id: &str) -> String {
    let desc = part_description(info, id);
    if desc.is_empty() { id.into() } else { format!("{id} · {desc}") }
}

pub(super) fn part_description(info: &Value, id: &str) -> String {
    let c = &info["components"][part(id)];
    let kind = c["kind"].as_str().unwrap_or_default();
    let value = property(kind).map(|p| p.display(c)).unwrap_or_default();
    if value.is_empty() { kind.into() } else { format!("{kind} · {value}") }
}

pub(super) fn compact_level(level: Level, value: f64) -> String {
    if level.unit == "%" {
        format!("{:.0}%", value.round())
    } else if (value - value.round()).abs() < 0.05 {
        format!("{:.0} {}", value.round(), level.unit)
    } else {
        format!("{value:.1} {}", level.unit)
    }
}

pub(super) fn adc_code(info: &Value, number: usize, mv: u16) -> Option<(u64, u64, u64)> {
    let adc = &info["interactive"]["adc"];
    let reference = adc["reference_mv"].as_u64().filter(|&n| n > 0)?;
    let esp = adc["gpios"][number].is_u64();
    let max = if !esp {
        1023
    } else if info["graph"]["parts"]["uno"] == "ESP esp32s2" {
        8191
    } else {
        4095
    };
    let code = (u64::from(mv) * max + if esp { reference / 2 } else { 0 }) / reference;
    Some((code, max, reference))
}

impl Row {
    pub(super) fn new(info: &Value, pin: &str, ends: Vec<String>, items: &[Item]) -> Self {
        let label = pin.strip_prefix("uno.").unwrap_or(pin);
        let adc = &info["interactive"]["adc"];
        let index = (0..16).find(|&i| {
            adc["mask"].as_u64().unwrap_or_default() & (1 << i) != 0
                && adc["gpios"][i].as_u64().map_or_else(|| format!("A{i}"), |n| format!("GPIO{n}")) == label
        });
        let mut devices = vec![];
        let mut number = 0;
        let mut mode = String::new();
        let mut detail = String::new();
        let mut group = if !pin.starts_with("uno.") {
            NET
        } else if matches!(label, "GND" | "3V3" | "5V") {
            POWER
        } else if ends.is_empty() {
            UNUSED
        } else {
            OTHER
        };
        if let Some(i) = index {
            group = ADC;
            number = i;
            mode = "ADC".into();
            detail = "Analog input · analogRead".into();
        }
        for item in items {
            match item.channel {
                Channel::Analog => {
                    if group == ADC && ends.iter().any(|s| part(s) == item.id) {
                        devices.push(item.id.clone());
                    }
                }
                Channel::Input(n) | Channel::Output(n) if label == format!("{}{n}", digital_prefix(info)) => {
                    devices.push(item.id.clone());
                    number = n as usize;
                    if matches!(item.channel, Channel::Input(_)) {
                        group = INPUT;
                        let v = &info["interactive"]["inputs"][&item.id];
                        let (name, wiring) = input_mode(v);
                        mode = if v["driven"] == true {
                            "Driven"
                        } else if v["active_high"] == true {
                            "Pull-down"
                        } else {
                            "Pull-up"
                        }
                        .into();
                        detail = format!("{name} · {wiring}");
                    } else {
                        group = OUTPUT;
                        mode = "Output".into();
                        detail = "OUTPUT · active-high".into();
                    }
                }
                Channel::Device(output, input) => {
                    let named = |pin: u64| label == format!("{}{pin}", digital_prefix(info));
                    let terminal = |name: &str| format!("{}.{name}", item.id);
                    if named(output) {
                        let name = if input.is_some() { terminal("TRIG") } else { item.id.clone() };
                        devices.push(name);
                        number = output as usize;
                        group = OUTPUT;
                        mode = "Pulses".into();
                        detail = "OUTPUT · pulses".into();
                    } else if input.is_some_and(named) {
                        devices.push(terminal("ECHO"));
                        number = input.unwrap_or_default() as usize;
                        group = INPUT;
                        mode = "Driven".into();
                        detail = "INPUT · driven by the sensor".into();
                    }
                }
                Channel::Display(names, pins) => {
                    for (terminal, pin) in names.iter().zip(pins) {
                        if label == digital_name(info, pin) {
                            devices.push(format!("{}.{terminal}", item.id));
                            number = pin as usize;
                            group = OUTPUT;
                            (mode, detail) = if names == I2C {
                                ("I2C".into(), "I2C · Wire library".into())
                            } else {
                                ("Data".into(), "OUTPUT · display data".into())
                            };
                        }
                    }
                }
                _ => {}
            }
        }
        // Version 1 has a fixed, independently validated kit and no interactive plan.
        if info["graph"]["version"] == 1 && info["ready"] == true {
            match label {
                "D2" => {
                    group = INPUT;
                    number = 2;
                    devices.push("sw".into());
                    mode = "Pull-up".into();
                    detail = "INPUT · external pull-up, active-low".into();
                }
                "D13" => {
                    group = OUTPUT;
                    number = 13;
                    devices.push("led".into());
                    mode = "Output".into();
                    detail = "OUTPUT · active-high".into();
                }
                _ => {}
            }
        }
        let adjacent: Vec<_> =
            ends.iter().filter(|p| p.as_str() != pin).map(|p| part(p)).filter(|&id| id != "uno").collect();
        let title = if !devices.is_empty() {
            devices.join(", ")
        } else if group == NET {
            ends.join(" · ")
        } else if !adjacent.is_empty() {
            adjacent.join(", ")
        } else if ends.is_empty() {
            "Unwired".into()
        } else {
            ends.iter().filter(|p| p.as_str() != pin).cloned().collect::<Vec<_>>().join(", ")
        };
        let mut search = format!(
            "{label} {} {title} {mode} {detail} {} {}",
            printed(info, label),
            GROUPS[group],
            ends.join(" ")
        );
        for id in devices.iter().map(String::as_str).chain(adjacent) {
            search.push(' ');
            search.push_str(&describe_part(info, id));
        }
        let kind = devices
            .first()
            .and_then(|id| info["components"][part(id)]["kind"].as_str())
            .unwrap_or_default()
            .to_owned();
        let led = devices.first().and_then(|id| {
            match (info["components"][part(id)]["kind"].as_str()?, id.split_once('.')) {
                ("LED", _) => Some(paint::symbol_state(info, id, None).tint),
                ("RGB LED", Some((_, color))) => Some(symbol::rgb_tint(color)),
                _ => None,
            }
        });
        Self {
            group,
            name: if pin.starts_with("uno.") { printed(info, label) } else { "Net" }.into(),
            pin: pin.into(),
            ends,
            devices,
            number,
            mode,
            detail,
            title,
            led,
            kind,
            search: search.to_lowercase(),
        }
    }

    /// Whether this is a pin of an item. Those of a device carry the name of their terminal.
    pub(super) fn names(&self, item: &Item) -> bool {
        let device = matches!(item.channel, Channel::Device(..) | Channel::Display(..));
        self.devices.iter().any(|name| *name == item.id || device && part(name) == item.id)
    }

    pub(super) fn output_state(
        &self,
        sample: Sample,
        contacts: &Contacts,
        device: Option<&Item>,
    ) -> (String, Color32, bool) {
        if !sample.ready {
            return (self.mode.clone(), DIM, false);
        }
        if let Some(item) = device
            && let Channel::Display(..) = item.channel
        {
            let picture = contacts.pictures.get(&item.id);
            let good = picture.and_then(Picture::good);
            let tone = good.map_or(DIM, |good| if good { TEAL } else { GOLD });
            return (picture.map_or("No data", Picture::short).into(), tone, good == Some(true));
        }
        if let Some(item) = device
            && matches!(item.channel, Channel::Device(..))
        {
            let reading = contacts.readings.get(&item.id).copied().unwrap_or_default();
            if item.level.is_none() {
                return match reading.signal {
                    Signal::Good(_) => (format!("{:.0}°", reading.degrees), TEAL, true),
                    Signal::Bad(_) => ("Bad pulse".into(), GOLD, false),
                    Signal::None => ("No pulses".into(), DIM, false),
                };
            }
            return match reading.signal {
                Signal::Good(_) => ("Triggered".into(), TEAL, true),
                Signal::Bad(_) => ("Short".into(), GOLD, false),
                Signal::None => ("Idle".into(), DIM, false),
            };
        }
        if sample.outputs & (1 << self.number) == 0 {
            return ("Undriven".into(), GOLD, false);
        }
        let high = sample.levels & (1 << self.number) != 0;
        let label = match self.kind.as_str() {
            "LED" | "RGB LED" => {
                if high {
                    "Lit"
                } else {
                    "Off"
                }
            }
            "Buzzer" => {
                if high {
                    "Sound"
                } else {
                    "Off"
                }
            }
            "Relay" => {
                if high {
                    "On"
                } else {
                    "Off"
                }
            }
            _ => {
                if high {
                    "HIGH"
                } else {
                    "LOW"
                }
            }
        };
        (label.into(), if high { TEAL } else { DIM }, high)
    }

    pub(super) fn digital_reading(&self, sample: Sample) -> (String, Color32, bool) {
        if !sample.ready {
            return (self.mode.clone(), DIM, false);
        }
        match self.group {
            ADC => sample.adc_mv.map_or_else(
                || ("Waiting".into(), DIM, false),
                |mv| (format!("{:.2} V", f64::from(mv[self.number]) / 1000.), FOCUS, false),
            ),
            INPUT => {
                let high = sample.levels & (1 << self.number) != 0;
                (if high { "HIGH" } else { "LOW" }.into(), if high { FOCUS } else { DIM }, high)
            }
            _ => (String::new(), DIM, false),
        }
    }
}
