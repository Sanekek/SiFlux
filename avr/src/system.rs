//! EEPROM, watchdog and sleep.
use crate::{Avr, Event, NEVER, io, slot};

pub(crate) struct Eeprom {
    pub bytes: Vec<u8>,
    control: u8,
    /// EEMPE allows a write to start until this cycle.
    armed_until: u64,
    busy: bool,
}

const EEPROM_INTERRUPT: u8 = 8;
const EEPROM_ARM: u8 = 4;
const EEPROM_WRITE: u8 = 2;
const EEPROM_READ: u8 = 1;

impl Eeprom {
    pub fn new(size: usize) -> Self {
        Self { bytes: vec![0xff; size], control: 0, armed_until: 0, busy: false }
    }

    pub fn restart(&mut self) {
        (self.control, self.armed_until, self.busy) = (0, 0, false);
    }

    pub fn read_control(&self, at: u64) -> u8 {
        let armed = if at < self.armed_until { EEPROM_ARM } else { 0 };
        self.control | armed | if self.busy { EEPROM_WRITE } else { 0 }
    }
}

impl Avr {
    pub(crate) fn write_eeprom_control(&mut self, value: u8, at: u64) {
        let address = u16::from_le_bytes([self.data[usize::from(io::EEARL)], self.data[usize::from(io::EEARH)]]);
        let address = usize::from(address) % self.eeprom.bytes.len();
        let armed = at <= self.eeprom.armed_until;
        let eeprom = &mut self.eeprom;
        eeprom.control = value & (0x30 | EEPROM_INTERRUPT);
        if value & EEPROM_ARM != 0 {
            eeprom.armed_until = at + 4;
        }
        if value & EEPROM_WRITE != 0 && armed && !eeprom.busy {
            let new = self.data[usize::from(io::EEDR)];
            let byte = &mut eeprom.bytes[address];
            // Programming only clears bits and erasing only sets them. One mode does both.
            let microseconds = match value >> 4 & 3 {
                0 => {
                    *byte = new;
                    3400
                }
                1 => {
                    *byte = 0xff;
                    1800
                }
                _ => {
                    *byte &= new;
                    1800
                }
            };
            eeprom.busy = true;
            eeprom.armed_until = 0;
            self.cycle += 2;
            self.schedule(slot::EEPROM, at + u64::from(self.clock_hz) * microseconds / 1_000_000);
        } else if value & EEPROM_READ != 0 && !eeprom.busy {
            self.data[usize::from(io::EEDR)] = eeprom.bytes[address];
            self.cycle += 4;
        }
        self.eeprom_request();
    }

    fn eeprom_request(&mut self) {
        self.request(self.spec.eeprom_ready, self.eeprom.control & EEPROM_INTERRUPT != 0 && !self.eeprom.busy);
    }

    pub(crate) fn eeprom_due(&mut self) {
        self.eeprom.busy = false;
        self.eeprom_request();
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Watchdog {
    pub control: u8,
    /// The timing and WDE may change until this cycle.
    unlocked_until: u64,
    /// The program has to restart before its next instruction.
    pub expired: bool,
}

const WATCHDOG_FLAG: u8 = 0x80;
const WATCHDOG_INTERRUPT: u8 = 0x40;
const WATCHDOG_CHANGE: u8 = 0x10;
const WATCHDOG_RESET: u8 = 0x08;
const WATCHDOG_TIME: u8 = 0x27;

impl Avr {
    pub(crate) fn write_watchdog(&mut self, value: u8, at: u64) {
        let old = self.watchdog.control;
        let flag = old & WATCHDOG_FLAG & !value;
        let protected = if at <= self.watchdog.unlocked_until && value & WATCHDOG_CHANGE == 0 {
            value & (WATCHDOG_RESET | WATCHDOG_TIME)
        } else {
            old & (WATCHDOG_RESET | WATCHDOG_TIME) | value & WATCHDOG_RESET
        };
        self.watchdog.control = flag | value & WATCHDOG_INTERRUPT | protected;
        if value & (WATCHDOG_CHANGE | WATCHDOG_RESET) == WATCHDOG_CHANGE | WATCHDOG_RESET {
            self.watchdog.unlocked_until = at + 4;
        }
        if (self.watchdog.control ^ old) & !WATCHDOG_FLAG != 0 {
            self.feed_watchdog(at);
        }
        self.watchdog_request();
    }

    /// Count from zero again.
    pub(crate) fn feed_watchdog(&mut self, at: u64) {
        let control = self.watchdog.control;
        let due = if control & (WATCHDOG_INTERRUPT | WATCHDOG_RESET) == 0 {
            NEVER
        } else {
            let steps = u64::from(control >> 2 & 8 | control & 7).min(9);
            // A 128 kHz oscillator, 2048 periods and up.
            at + (2048 << steps) * u64::from(self.clock_hz) / 128_000
        };
        self.schedule(slot::WATCHDOG, due);
    }

    fn watchdog_request(&mut self) {
        let both = WATCHDOG_FLAG | WATCHDOG_INTERRUPT;
        self.request(self.spec.watchdog, self.watchdog.control & both == both);
    }

    pub(crate) fn watchdog_due(&mut self, at: u64) {
        if self.watchdog.control & WATCHDOG_INTERRUPT != 0 {
            self.watchdog.control |= WATCHDOG_FLAG;
            self.watchdog_request();
            self.feed_watchdog(at);
        } else {
            self.watchdog.expired = true;
            self.emit(at, Event::Reset);
        }
    }

    /// The interrupt runs once, and a second timeout then resets the chip.
    pub(crate) fn watchdog_served(&mut self) {
        self.watchdog.control &= !WATCHDOG_FLAG;
        if self.watchdog.control & WATCHDOG_RESET != 0 {
            self.watchdog.control &= !WATCHDOG_INTERRUPT;
        }
        self.watchdog_request();
    }
}

/// Peripheral clocks that stopped when the chip fell asleep.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pause {
    since: u64,
    due: [u64; slot::EEPROM],
    /// CPU cycles until the oscillator is stable again.
    start_up: u64,
}

impl Avr {
    pub(crate) fn sleep(&mut self, at: u64) {
        let control = self.data[usize::from(io::SMCR)];
        if control & 1 == 0 {
            return;
        }
        self.asleep = true;
        self.deadline = 0;
        let mode = control >> 1 & 7;
        if mode == 0 {
            return;
        }
        self.catch_up(at);
        for n in 0..self.timers.len() {
            self.sync_timer(n, at);
        }
        if mode == 1 {
            self.quiet_conversion(at);
        }
        let due = std::array::from_fn(|i| if mode == 1 && i == slot::ADC { NEVER } else { self.due[i] });
        for i in (0..slot::EEPROM).filter(|&i| mode != 1 || i != slot::ADC) {
            self.due[i] = NEVER;
        }
        self.next_due = self.due.into_iter().min().expect("slots");
        self.pause = Some(Pause { since: at, due, start_up: if matches!(mode, 2 | 3) { 16384 } else { 6 } });
    }

    pub(crate) fn wake(&mut self) {
        self.asleep = false;
        self.cycle += 4;
        let Some(pause) = self.pause.take() else { return };
        self.cycle += pause.start_up;
        let slept = self.cycle - pause.since;
        for (i, &due) in pause.due.iter().enumerate() {
            if due != NEVER {
                self.due[i] = due + slept;
            }
        }
        self.edges.iter_mut().for_each(|edge| edge.delay(slept));
        self.pause_timers(pause.since, self.cycle);
    }
}
