//! Bounded observations of the existing interactive panel. Its mailbox has no
//! virtual timestamp or sequence counter. Never use these samples for scoring.
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Default)]
pub(crate) struct Probe {
    start: Option<Instant>,
    samples: Vec<(u64, u32)>,
    commands: Vec<(u64, u16)>,
}

impl Probe {
    pub fn tick(&mut self, now: Instant, sample: u32, contact: u8) -> u16 {
        if sample & 1 == 0 {
            return 0;
        }
        let ms = now
            .duration_since(*self.start.get_or_insert(now))
            .as_millis() as u64;
        // Read the preceding publication before issuing the next command.
        // Advance at most one phase at a time even if the host stalls.
        let mut command = 0;
        if contact != 0 && ms >= 1000 && (ms < 2000 || self.commands.len() == 1) {
            command = 1 << contact;
        }
        if ms >= 3000 && (contact == 0 || self.commands.len() >= 3) {
            command = 1; // graceful stop
        }
        if self.commands.last().is_none_or(|&(_, old)| old != command) {
            self.commands.push((ms, command));
        }
        // Parent ticks are at least 10 ms apart. Also cap storage independently.
        if self.samples.len() < 512 {
            self.samples.push((ms, sample));
        }
        command
    }

    pub fn report(&self, contact: u8, total: u64, uart: &[u8]) -> crate::Result<Value> {
        if self.commands.last().map(|x| x.1) != Some(1) || self.samples.len() >= 512 {
            return Err("incomplete pin capture".into());
        }
        let mut pins = serde_json::Map::new();
        for pin in 2..=13 {
            let mut changes = vec![];
            let mut previous = None;
            let mut omitted = 0;
            for &(ms, sample) in &self.samples {
                let output = sample & (1 << (16 + pin)) != 0;
                let high = sample & (1 << pin) != 0;
                if previous != Some((output, high)) {
                    previous = Some((output, high));
                    if changes.len() < 12 {
                        changes.push((ms, output, high));
                    } else {
                        omitted += 1;
                    }
                }
            }
            pins.insert(
                format!("D{pin}"),
                json!({"samples":changes,"omitted":omitted}),
            );
        }
        Ok(json!({
            "coverage":"Latest panel samples only. Host ms since first poll, not MCU time. May repeat or miss changes. Input levels may float. No timing or electrical verdict.",
            "columns":["host_ms","output","high"],
            "polls":self.samples.len(),
            "pins":pins,
            "contact_pin_or_zero":contact,
            "command_columns":["host_ms","closed_pin_mask_or_1_to_stop"],
            "commands":self.commands,
            "uart_total":total,"uart_omitted":total.saturating_sub(uart.len() as u64),
            "uart":uart
        }))
    }

    pub fn raw(&self) -> Value {
        json!({"columns":["host_ms","panel_word"],"samples":self.samples,
               "encoding":"bit 0 ready, bits 2..13 level, bits 18..29 output, Uno D2..D13"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn commands_and_sample_gaps() {
        let mut probe = Probe::default();
        let start = Instant::now();
        let mut tick = |ms, sample| probe.tick(start + Duration::from_millis(ms), sample, 3);
        assert_eq!(tick(0, 0), 0);
        assert_eq!(tick(10, 1), 0);
        for i in 1..=14 {
            tick(10 + i * 10, 1 | (1 << 29) | ((i as u32 % 2) << 13));
        }
        assert_eq!(tick(1010, 1), 8);
        assert_eq!(tick(2010, 1), 0);
        assert_eq!(tick(3010, 1), 1);
        let report = probe.report(3, 4100, &[0; 4096]).unwrap();
        assert_eq!(report["pins"]["D13"]["samples"][1], json!([10, true, true]));
        assert_eq!(report["pins"]["D13"]["omitted"], 4);
        assert_eq!(report["uart_omitted"], 4);
        assert_eq!(
            report["commands"],
            json!([[0, 0], [1000, 8], [2000, 0], [3000, 1]])
        );
        assert!(Probe::default().report(0, 0, &[]).is_err());
    }
}
