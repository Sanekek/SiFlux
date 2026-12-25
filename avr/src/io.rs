//! Which peripheral answers at each I/O address.
use crate::{
    Avr, Chip, Gap, chip, high_speed, slot,
    timer::{Prescaler, Size},
};

/// Registers below this address may belong to a peripheral.
pub(crate) const REGISTERS: usize = 0x200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reg {
    /// Stores what is written.
    Plain,
    Pin(u8),
    Ddr(u8),
    Port(u8),
    TimerFlags(u8),
    TimerMask(u8),
    /// Timer number and register offset.
    Timer(u8, u8),
    PrescalerReset,
    ExternalFlags,
    ExternalMask,
    ExternalSense,
    ChangeFlags,
    ChangeControl,
    ChangeMask,
    /// UART number and register offset.
    Uart(u8, u8),
    Adc(u8),
    Spi(u8),
    I2c(u8),
    EepromControl,
    McuControl,
    Watchdog,
    SpLow,
    SpHigh,
    Sreg,
    Rampz,
    Eind,
    /// Timer 4 of the 32U4 and the PLL that can feed it. The address picks the register.
    HighSpeed,
    /// Works like a plain register but does nothing yet.
    Unmodeled(Gap),
}

pub(crate) const EECR: u16 = 0x3f;
pub(crate) const EEDR: u16 = 0x40;
pub(crate) const EEARL: u16 = 0x41;
pub(crate) const EEARH: u16 = 0x42;
pub(crate) const PCICR: u16 = 0x68;
pub(crate) const PCMSK0: u16 = 0x6b;
pub(crate) const EIMSK: u16 = 0x3d;
pub(crate) const EICRA: u16 = 0x69;
pub(crate) const SMCR: u16 = 0x53;
pub(crate) const MCUCR: u16 = 0x55;

pub(crate) const TIMER_BASE: [u16; 6] = [0x44, 0x80, 0xb0, 0x90, 0xa0, 0x120];
const UART_BASE: [u16; 4] = [0xc0, 0xc8, 0xd0, 0x130];

pub(crate) fn map(chip: Chip) -> Box<[Reg; REGISTERS]> {
    let spec = chip.spec();
    let mut map = Box::new([Reg::Plain; REGISTERS]);
    let mut put = |address: u16, reg| map[usize::from(address)] = reg;
    for &letter in spec.ports {
        let port = chip::port_index(letter);
        let address = chip::port_address(port);
        put(address, Reg::Pin(port as u8));
        put(address + 1, Reg::Ddr(port as u8));
        put(address + 2, Reg::Port(port as u8));
    }
    for timer in spec.timers {
        let n = timer.index as u8;
        if chip == Chip::Atmega32u4 && n == 4 {
            high_speed::REGISTERS.iter().for_each(|&address| put(address, Reg::HighSpeed));
            continue;
        }
        put(0x35 + u16::from(n), Reg::TimerFlags(n));
        put(0x6e + u16::from(n), Reg::TimerMask(n));
        for offset in 0..if matches!(n, 0 | 2) { 5 } else { 14 } {
            if offset != 3 || matches!(n, 0 | 2) {
                put(TIMER_BASE[timer.index] + offset, Reg::Timer(n, offset as u8));
            }
        }
    }
    for uart in spec.uarts {
        for offset in [0, 1, 2, 4, 5, 6] {
            put(UART_BASE[uart.index] + offset, Reg::Uart(uart.index as u8, offset as u8));
        }
    }
    for offset in 0..5 {
        put(0x78 + offset, Reg::Adc(offset as u8));
    }
    for offset in 0..3 {
        put(0x4c + offset, Reg::Spi(offset as u8));
    }
    for offset in 0..6 {
        put(0xb8 + offset, Reg::I2c(offset as u8));
    }
    put(0x3b, Reg::ChangeFlags);
    put(0x3c, Reg::ExternalFlags);
    put(EIMSK, Reg::ExternalMask);
    put(EECR, Reg::EepromControl);
    put(0x43, Reg::PrescalerReset);
    put(0x50, Reg::Unmodeled(Gap::AnalogComparator));
    put(MCUCR, Reg::McuControl);
    put(0x5d, Reg::SpLow);
    put(0x5e, Reg::SpHigh);
    put(0x5f, Reg::Sreg);
    put(0x60, Reg::Watchdog);
    put(0x61, Reg::Unmodeled(Gap::ClockPrescaler));
    put(PCICR, Reg::ChangeControl);
    put(EICRA, Reg::ExternalSense);
    if spec.external.len() > 4 {
        put(EICRA + 1, Reg::ExternalSense);
    }
    for group in 0..spec.change.len() as u16 {
        put(PCMSK0 + group, Reg::ChangeMask);
    }
    if spec.extended_flash {
        put(0x5b, Reg::Rampz);
        put(0x74, Reg::Unmodeled(Gap::ExternalMemory));
    }
    if spec.long_pc {
        put(0x5c, Reg::Eind);
    }
    if spec.timers.iter().any(|t| t.index == 2) {
        put(0xb6, Reg::Unmodeled(Gap::AsynchronousTimer));
    }
    if chip == Chip::Atmega32u4 {
        put(0xd8, Reg::Unmodeled(Gap::Usb));
    }
    map
}

impl Avr {
    /// Read an I/O register at cycle `at`.
    pub(crate) fn read_io(&mut self, address: u16, at: u64) -> u8 {
        if self.next_due <= at {
            self.catch_up(at);
        }
        let plain = self.data[usize::from(address)];
        match self.map[usize::from(address)] {
            Reg::Pin(p) => self.ports[usize::from(p)].read(at),
            Reg::Ddr(p) => self.ports[usize::from(p)].ddr,
            Reg::Port(p) => self.ports[usize::from(p)].port,
            Reg::TimerFlags(n) => {
                self.sync_timer(usize::from(n), at);
                self.timers[usize::from(n)].flags
            }
            Reg::TimerMask(n) => self.timers[usize::from(n)].mask,
            Reg::Timer(n, offset) => {
                self.sync_timer(usize::from(n), at);
                self.timers[usize::from(n)].read(offset)
            }
            Reg::ExternalFlags => self.external.flags,
            Reg::ChangeFlags => self.external.change_flags,
            Reg::Uart(n, offset) => self.read_uart(usize::from(n), offset),
            Reg::Adc(offset) => self.read_adc(offset),
            Reg::Spi(offset) => self.read_spi(offset),
            Reg::I2c(offset) => self.read_i2c(offset),
            Reg::EepromControl => self.eeprom.read_control(at),
            Reg::Watchdog => self.watchdog.control,
            Reg::SpLow => self.sp as u8,
            Reg::SpHigh => (self.sp >> 8) as u8,
            Reg::Sreg => self.sreg,
            Reg::Rampz => self.rampz,
            Reg::Eind => self.eind,
            Reg::HighSpeed => self.read_high_speed(address, at),
            Reg::Unmodeled(Gap::AnalogComparator) => {
                self.note(Gap::AnalogComparator);
                plain
            }
            Reg::Plain
            | Reg::PrescalerReset
            | Reg::ExternalMask
            | Reg::ExternalSense
            | Reg::ChangeControl
            | Reg::ChangeMask
            | Reg::McuControl
            | Reg::Unmodeled(_) => plain,
        }
    }

    /// Write an I/O register. The write takes effect at cycle `at`, when the instruction ends.
    pub(crate) fn write_io(&mut self, address: u16, value: u8, at: u64) {
        if self.next_due <= at {
            self.catch_up(at);
        }
        match self.map[usize::from(address)] {
            Reg::Pin(p) => {
                self.ports[usize::from(p)].port ^= value;
                self.settle(usize::from(p), at);
            }
            Reg::Ddr(p) => {
                self.ports[usize::from(p)].ddr = value;
                self.settle(usize::from(p), at);
            }
            Reg::Port(p) => {
                self.ports[usize::from(p)].port = value;
                self.settle(usize::from(p), at);
            }
            Reg::TimerFlags(n) => {
                self.sync_timer(usize::from(n), at);
                self.timers[usize::from(n)].flags &= !value;
                self.plan_timer(usize::from(n));
            }
            Reg::TimerMask(n) => {
                self.sync_timer(usize::from(n), at);
                self.timers[usize::from(n)].mask = value & 0x2f;
                self.plan_timer(usize::from(n));
            }
            Reg::Timer(n, offset) => self.write_timer(usize::from(n), offset, value, at),
            Reg::PrescalerReset => self.reset_prescalers(value, at),
            Reg::ExternalFlags => {
                self.external.flags &= !value;
                self.external_requests();
            }
            Reg::ChangeFlags => {
                self.external.change_flags &= !value;
                self.external_requests();
            }
            Reg::ExternalMask | Reg::ExternalSense | Reg::ChangeControl | Reg::ChangeMask => {
                self.data[usize::from(address)] = value;
                self.external_requests();
            }
            Reg::Uart(n, offset) => self.write_uart(usize::from(n), offset, value, at),
            Reg::Adc(offset) => self.write_adc(offset, value, at),
            Reg::Spi(offset) => self.write_spi(offset, value, at),
            Reg::I2c(offset) => self.write_i2c(offset, value, at),
            Reg::EepromControl => self.write_eeprom_control(value, at),
            Reg::McuControl => {
                self.data[usize::from(address)] = value;
                for port in 0..chip::PORTS {
                    self.settle(port, at);
                }
            }
            Reg::Watchdog => self.write_watchdog(value, at),
            Reg::SpLow => self.sp = self.sp & 0xff00 | u16::from(value),
            Reg::SpHigh => self.sp = self.sp & 0x00ff | u16::from(value) << 8,
            Reg::Sreg => self.set_sreg(value, at),
            Reg::Rampz => self.rampz = value,
            Reg::Eind => self.eind = value,
            Reg::Unmodeled(gap) => {
                // Bits that switch the feature on. Setting everything to zero is not a use of it.
                let on = match gap {
                    Gap::AnalogComparator => 0x08,
                    Gap::AsynchronousTimer => 0x20,
                    Gap::ExternalMemory => 0x80,
                    // Arduino's core starts USB for every sketch, whether it prints to it or not.
                    Gap::Usb => 0x80,
                    Gap::ClockPrescaler => 0x0f,
                    _ => 0xff,
                };
                if value & on != 0 {
                    self.note(gap);
                }
                self.data[usize::from(address)] = value;
            }
            Reg::HighSpeed => self.write_high_speed(address, value, at),
            Reg::Plain => self.data[usize::from(address)] = value,
        }
    }

    /// SBI and CBI touch one bit, also in registers where writing a one clears a flag.
    pub(crate) fn write_io_bit(&mut self, address: u16, mask: u8, set: bool, at: u64) {
        let value = match self.map[usize::from(address)] {
            Reg::Pin(_) | Reg::TimerFlags(_) | Reg::ExternalFlags | Reg::ChangeFlags => mask * u8::from(set),
            Reg::HighSpeed if address == high_speed::TIFR4 => mask * u8::from(set),
            _ => {
                let old = self.read_io(address, at - 1);
                if set { old | mask } else { old & !mask }
            }
        };
        self.write_io(address, value, at);
    }

    /// The hardware clears a flag when its interrupt starts.
    pub(crate) fn acknowledge(&mut self, vector: u8) {
        for timer in self.spec.timers {
            if let Some(bit) = timer.vectors.iter().position(|&v| v == vector) {
                self.timers[timer.index].flags &= !(1 << bit);
                self.plan_timer(timer.index);
                return;
            }
        }
        if let Some(uart) = self.spec.uarts.iter().find(|u| u.vector + 2 == vector) {
            self.uarts[uart.index].sent = false;
            self.uart_requests(uart.index);
        } else if vector == self.spec.spi {
            self.spi.finished = false;
            self.request(vector, false);
        } else if vector == self.spec.adc {
            self.adc.finished();
            self.request(vector, false);
        } else if vector == self.spec.watchdog {
            self.watchdog_served();
        } else if usize::from(vector) <= self.spec.external.len() {
            self.external.flags &= !(1 << (vector - 1));
            self.external_requests();
        } else if (self.spec.change_vector..self.spec.change_vector + self.spec.change.len() as u8)
            .contains(&vector)
        {
            self.external.change_flags &= !(1 << (vector - self.spec.change_vector));
            self.external_requests();
        }
    }

    /// Back to the reset vector. RAM and EEPROM keep their contents. As Arduino's boot loader does,
    /// this leaves the watchdog off and MCUSR at zero.
    pub(crate) fn restart(&mut self) {
        let at = self.cycle;
        for address in 0x20..self.spec.ram_start {
            self.data[usize::from(address)] = 0;
        }
        self.pc = 0;
        self.passing = None;
        self.sp = self.spec.ram_end;
        self.sreg = 0;
        self.rampz = 0;
        self.eind = 0;
        self.irq = 0;
        self.asleep = false;
        self.due = [crate::NEVER; slot::COUNT];
        self.next_due = crate::NEVER;
        self.external = Default::default();
        self.timers = Default::default();
        self.edges.clear();
        for (n, timer) in self.timers.iter_mut().enumerate() {
            timer.start(
                match n {
                    0 | 2 => Size::Byte,
                    4 if self.chip == Chip::Atmega32u4 => Size::HighSpeed,
                    _ => Size::Word,
                },
                at,
            );
        }
        self.prescalers = [Prescaler { base: at, held: false }; 3];
        if self.chip == Chip::Atmega32u4 {
            self.restart_high_speed();
        }
        self.uarts = Default::default();
        self.adc.restart();
        self.spi = Default::default();
        self.i2c = Default::default();
        self.eeprom.restart();
        self.watchdog = Default::default();
        self.pause = None;
        for port in 0..chip::PORTS {
            self.ports[port].restart();
            self.settle(port, at);
        }
    }
}
