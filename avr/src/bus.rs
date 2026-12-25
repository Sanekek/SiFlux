//! SPI and I2C controllers. The host plays the devices. Bus waveforms are not put on the pins.
use crate::{Avr, Event, Gap, I2c, NEVER, slot};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spi {
    control: u8,
    double: bool,
    data: u8,
    pub answer: Option<u8>,
    busy: bool,
    pub finished: bool,
    collision: bool,
    /// SPSR was read with the flag set. Touching SPDR now clears it.
    seen: bool,
}

impl Spi {
    /// Between a byte in the data register and one with its first bit on the wire at the top.
    fn ordered(&self, byte: u8) -> u8 {
        if self.control & 0x20 != 0 { byte.reverse_bits() } else { byte }
    }
}

impl Avr {
    pub(crate) fn read_spi(&mut self, offset: u8) -> u8 {
        let spi = &mut self.spi;
        match offset {
            0 => spi.control,
            1 => {
                spi.seen = spi.finished || spi.collision;
                u8::from(spi.finished) << 7 | u8::from(spi.collision) << 6 | u8::from(spi.double)
            }
            _ => {
                let data = spi.data;
                self.touch_spi_data();
                data
            }
        }
    }

    fn touch_spi_data(&mut self) {
        if std::mem::take(&mut self.spi.seen) {
            (self.spi.finished, self.spi.collision) = (false, false);
            self.spi_request();
        }
    }

    fn spi_request(&mut self) {
        self.request(self.spec.spi, self.spi.finished && self.spi.control & 0xc0 == 0xc0);
    }

    pub(crate) fn write_spi(&mut self, offset: u8, value: u8, at: u64) {
        match offset {
            0 => {
                self.spi.control = value;
                if value & 0x50 == 0x40 {
                    self.note(Gap::SpiTarget);
                }
                // Another controller pulling SS low takes the bus.
                if value & 0x50 == 0x50 && self.is_held_low(self.spec.slave_select) {
                    self.spi.control &= !0x10;
                    self.spi.finished = true;
                }
                self.spi_request();
            }
            1 => self.spi.double = value & 1 != 0,
            _ => {
                self.touch_spi_data();
                if self.spi.busy {
                    self.spi.collision = true;
                } else if self.spi.control & 0x50 == 0x50 {
                    self.spi.busy = true;
                    self.spi.finished = false;
                    self.spi.answer = None;
                    self.emit(at, Event::Spi { byte: self.spi.ordered(value) });
                    let divider = [4, 16, 64, 128][usize::from(self.spi.control & 3)] >> u8::from(self.spi.double);
                    self.schedule(slot::SPI, at + 8 * divider);
                }
            }
        }
    }

    pub(crate) fn spi_due(&mut self, _at: u64) {
        self.spi.busy = false;
        self.spi.finished = true;
        let answer = self.spi.answer.unwrap_or(if self.level(self.spec.spi_input) { 0xff } else { 0 });
        self.spi.data = self.spi.ordered(answer);
        self.spi_request();
    }
}

mod twcr {
    pub const DONE: u8 = 0x80;
    pub const ACKNOWLEDGE: u8 = 0x40;
    pub const START: u8 = 0x20;
    pub const STOP: u8 = 0x10;
    pub const ENABLE: u8 = 0x04;
    pub const INTERRUPT: u8 = 0x01;
}

const IDLE: u8 = 0xf8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct I2cController {
    rate: u8,
    prescaler: u8,
    status: u8,
    control: u8,
    data: u8,
    pub answer: Option<u8>,
    /// What the bus is doing now.
    action: Option<I2c>,
    /// Between a start and a stop condition.
    owns_bus: bool,
}

impl Default for I2cController {
    fn default() -> Self {
        Self {
            rate: 0,
            prescaler: 0,
            status: IDLE,
            control: 0,
            data: 0xff,
            answer: None,
            action: None,
            owns_bus: false,
        }
    }
}

impl I2cController {
    /// CPU cycles per bit.
    const fn bit(&self) -> u64 {
        16 + 2 * (self.rate as u64) * (1 << (2 * self.prescaler))
    }
}

impl Avr {
    pub(crate) fn read_i2c(&mut self, offset: u8) -> u8 {
        let i2c = &self.i2c;
        match offset {
            0 => i2c.rate,
            1 => i2c.status | i2c.prescaler,
            3 => i2c.data,
            4 => i2c.control,
            _ => self.data[0xb8 + usize::from(offset)],
        }
    }

    fn i2c_request(&mut self) {
        let both = twcr::DONE | twcr::INTERRUPT;
        self.request(self.spec.twi, self.i2c.control & both == both);
    }

    pub(crate) fn write_i2c(&mut self, offset: u8, value: u8, at: u64) {
        match offset {
            0 => self.i2c.rate = value,
            1 => self.i2c.prescaler = value & 3,
            3 => self.i2c.data = value,
            4 => {
                let clears = value & twcr::DONE != 0;
                let done = self.i2c.control & twcr::DONE & !value;
                self.i2c.control = value & !(twcr::DONE | 0x08) | done;
                if value & twcr::ENABLE == 0 {
                    self.i2c = I2cController {
                        rate: self.i2c.rate,
                        prescaler: self.i2c.prescaler,
                        control: self.i2c.control,
                        ..Default::default()
                    };
                    self.schedule(slot::I2C, NEVER);
                } else if clears && self.i2c.action.is_none() {
                    self.next_i2c_action(at);
                }
                self.i2c_request();
            }
            _ => {
                self.data[0xb8 + usize::from(offset)] = value;
                if offset == 2 && value >> 1 != 0 {
                    self.note(Gap::I2cTarget);
                }
            }
        }
    }

    fn next_i2c_action(&mut self, at: u64) {
        let i2c = &self.i2c;
        let wants = |bit| i2c.control & bit != 0;
        let (action, bits) = if wants(twcr::STOP) && i2c.owns_bus {
            (I2c::Stop, 1)
        } else if wants(twcr::START) {
            (I2c::Start, 1)
        } else {
            match i2c.status {
                0x08 | 0x10 => (I2c::Address(i2c.data >> 1, i2c.data & 1 != 0), 9),
                0x18 | 0x20 | 0x28 | 0x30 => (I2c::Write(i2c.data), 9),
                0x40 | 0x50 => (I2c::Read(wants(twcr::ACKNOWLEDGE)), 9),
                _ => {
                    self.i2c.control &= !twcr::STOP;
                    return;
                }
            }
        };
        self.i2c.answer = None;
        self.i2c.action = Some(action);
        self.emit(at, Event::I2c(action));
        self.schedule(slot::I2C, at + bits * self.i2c.bit());
    }

    pub(crate) fn i2c_due(&mut self, at: u64) {
        let Some(action) = self.i2c.action.take() else { return };
        let answer = self.i2c.answer;
        let known = answer.is_some();
        self.i2c.status = match action {
            I2c::Start => {
                if std::mem::replace(&mut self.i2c.owns_bus, true) {
                    0x10
                } else {
                    0x08
                }
            }
            I2c::Address(_, false) => {
                if known {
                    0x18
                } else {
                    0x20
                }
            }
            I2c::Address(_, true) => {
                if known {
                    0x40
                } else {
                    0x48
                }
            }
            I2c::Write(_) => {
                if known {
                    0x28
                } else {
                    0x30
                }
            }
            I2c::Read(more) => {
                // Nobody pulls the line low, so an unanswered read is all ones.
                self.i2c.data = answer.unwrap_or(0xff);
                if more { 0x50 } else { 0x58 }
            }
            I2c::Stop => {
                self.i2c.control &= !twcr::STOP;
                self.i2c.owns_bus = false;
                self.i2c.status = IDLE;
                if self.i2c.control & twcr::START != 0 {
                    self.next_i2c_action(at);
                }
                return;
            }
        };
        self.i2c.control |= twcr::DONE;
        self.i2c_request();
    }
}
