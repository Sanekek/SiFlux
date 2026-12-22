//! A three-second pin test that can pulse one contact. It looks at the panel's latest sample every
//! 10 ms or more, so never use it for scoring.
use crate::desktop::{Sample, probe_pin};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Probe {
    start: Option<u64>,
    samples: Vec<(u64, Sample)>,
    commands: Vec<(u64, u128)>,
}

impl Probe {
    /// `now` is in milliseconds, of the simulated chip where the simulator can tell.
    pub fn tick(&mut self, now: u64, sample: Sample, contact: u8) -> u128 {
        if !sample.ready {
            return 0;
        }
        let ms = now - *self.start.get_or_insert(now);
        // Read the preceding publication before issuing the next command.
        // Advance at most one phase at a time even if the host stalls.
        let mut command = 0;
        if contact != 0 && ms >= 1000 && (ms < 2000 || self.commands.len() == 1) {
            command = 1 << (probe_pin(contact) + 2);
        }
        if ms >= 3000 && (contact == 0 || self.commands.len() >= 3) {
            command = 1; // graceful stop
        }
        if self.commands.last().is_none_or(|&(_, old)| old != command) {
            self.commands.push((ms, command));
        }
        // Ticks are at least 10 ms apart. Also cap storage independently.
        if self.samples.len() < 512 {
            self.samples.push((ms, sample));
        }
        command
    }

    pub fn report(
        &self,
        labels: impl Iterator<Item = (u8, String)>,
        contact: u8,
        total: u64,
        uart: &[u8],
    ) -> crate::Result<Value> {
        if self.commands.last().map(|x| x.1) != Some(1) || self.samples.len() >= 512 {
            return Err("incomplete pin capture".into());
        }
        let mut pins = serde_json::Map::new();
        for (pin, label) in labels {
            let mut changes = vec![];
            let mut previous = None;
            let mut omitted = 0;
            for &(ms, sample) in &self.samples {
                let output = sample.outputs & (1 << pin) != 0;
                let high = sample.levels & (1 << pin) != 0;
                if previous != Some((output, high)) {
                    previous = Some((output, high));
                    if changes.len() < 12 {
                        changes.push((ms, output, high));
                    } else {
                        omitted += 1;
                    }
                }
            }
            pins.insert(label, json!({"samples":changes,"omitted":omitted}));
        }
        Ok(json!({
            "coverage":"Samples at least 10 ms apart, in ms since the first one. May repeat or miss changes. Input levels may float. No timing or electrical verdict.",
            "columns":["ms","output","high"],
            "polls":self.samples.len(),
            "pins":pins,
            "contact_pin":(contact!=0).then_some(probe_pin(contact)),
            "command_columns":["ms","command_hex (bit 0 stop, bit n+2 closed)"],
            "commands":self.commands.iter().map(|(ms,c)|(*ms,format!("{c:x}"))).collect::<Vec<_>>(),
            "uart_total":total,"uart_omitted":total.saturating_sub(uart.len() as u64),
            "uart":uart
        }))
    }

    pub fn raw(&self) -> Value {
        json!({"columns":["ms","levels_hex","outputs_hex"],"samples":self.samples.iter().map(|(ms,s)|(*ms,format!("{:x}",s.levels),format!("{:x}",s.outputs))).collect::<Vec<_>>(),
               "encoding":"hexadecimal masks, bit n corresponds to pin n"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_sample_gaps() {
        let mut probe = Probe::default();
        let mut tick = |ms, sample| probe.tick(ms, sample, 3);
        assert_eq!(tick(0, Sample::default()), 0);
        assert_eq!(tick(10, Sample { ready: true, ..Default::default() }), 0);
        for i in 1..=14 {
            tick(
                10 + i * 10,
                Sample { adc_mv: None, ready: true, outputs: 1 << 13, levels: ((i as u128 % 2) << 13) },
            );
        }
        assert_eq!(tick(1010, Sample { ready: true, ..Default::default() }), 32);
        assert_eq!(tick(2010, Sample { ready: true, ..Default::default() }), 0);
        assert_eq!(tick(3010, Sample { ready: true, ..Default::default() }), 1);
        let labels = || (0..20).map(|n| (n, format!("D{n}")));
        let report = probe.report(labels(), 3, 4100, &[0; 4096]).unwrap();
        assert_eq!(report["pins"]["D13"]["samples"][1], json!([10, true, true]));
        assert_eq!(report["pins"]["D13"]["omitted"], 4);
        assert_eq!(report["uart_omitted"], 4);
        assert_eq!(report["commands"], json!([[0, "0"], [1000, "20"], [2000, "0"], [3000, "1"]]));
        assert!(Probe::default().report(labels(), 0, 0, &[]).is_err());
    }
}
