//! Simulator for the AVR chips on Arduino boards, written from the Microchip datasheets and the
//! AVR instruction set manual.
//!
//! Time is counted in CPU cycles. Peripherals do no work between events: each one knows the cycle
//! at which it next changes something, and catches up when the program looks at it.
//!
//! ```
//! use siflux_avr::{Avr, Chip, Host, Pin, Pins};
//!
//! struct Led(Vec<(u64, bool)>);
//! impl Host for Led {
//!     fn pins(&mut self, cycle: u64, port: char, pins: Pins) {
//!         if port == 'B' {
//!             self.0.push((cycle, pins.levels & 0x20 != 0));
//!         }
//!     }
//! }
//!
//! // sbi DDRB, 5 / sbi PORTB, 5 / rjmp .-2
//! let program = [0x25, 0x9a, 0x2d, 0x9a, 0xff, 0xcf];
//! let mut avr = Avr::new(Chip::Atmega328p, 16_000_000, &program)?;
//! let mut led = Led(Vec::new());
//! avr.run(&mut led, 1000)?;
//! assert!(avr.level(Pin::new('B', 5)));
//! assert_eq!(led.0.last(), Some(&(4, true)));
//! # Ok::<(), siflux_avr::Error>(())
//! ```
#![forbid(unsafe_code)]

mod adc;
mod breakpoints;
mod bus;
mod chip;
mod cpu;
mod decode;
mod high_speed;
mod io;
mod pins;
mod system;
mod timer;
mod uart;

#[cfg(test)]
mod tests;

pub use adc::Supply;
pub use chip::{Chip, Pin};

use chip::{PORTS, Spec};
use decode::{Op, decode};
use io::Reg;
use std::{collections::BTreeMap, fmt};

/// The version of this simulator, for records of what it was used for.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Carry, zero, negative, overflow, sign, half carry, transfer and global interrupt enable.
pub(crate) mod flag {
    pub const C: u8 = 1;
    pub const Z: u8 = 2;
    pub const N: u8 = 4;
    pub const V: u8 = 8;
    pub const S: u8 = 16;
    pub const H: u8 = 32;
    pub const T: u8 = 64;
    pub const I: u8 = 128;
}

/// Everything around the chip. Calls arrive in time order with the exact cycle.
pub trait Host {
    /// A pin of this port changed its level, direction or pull-up.
    fn pins(&mut self, _cycle: u64, _port: char, _pins: Pins) {}
    /// A UART finished sending a byte.
    fn serial(&mut self, _cycle: u64, _uart: usize, _byte: u8) {}
    /// The voltage on an ADC channel in millivolts, asked at the moment of sampling.
    fn analog(&mut self, _cycle: u64, _channel: usize) -> f32 {
        0.0
    }
    /// The SPI controller sends a byte and receives the answer. The highest bit of both travels
    /// first, whatever order the sketch chose. `None` means nobody answered, so the controller reads
    /// the level of its input pin.
    fn spi(&mut self, _cycle: u64, _byte: u8) -> Option<u8> {
        None
    }
    /// The I2C controller did something. A device answers a read with a byte, and acknowledges an
    /// address or a written byte with any value. `None` means nobody answered.
    fn i2c(&mut self, _cycle: u64, _action: I2c) -> Option<u8> {
        None
    }
    /// The watchdog restarted the program.
    fn reset(&mut self, _cycle: u64) {}
}

/// Nothing connected.
impl Host for () {}

/// The pins of one port. Bit n is pin n.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pins {
    pub levels: u8,
    /// Pins that the chip drives.
    pub outputs: u8,
    /// Inputs that the chip's own pull-up holds.
    pub pull_ups: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2c {
    Start,
    /// A 7-bit address, and whether the controller wants to read.
    Address(u8, bool),
    Write(u8),
    /// The flag tells whether the controller acknowledges the byte and wants more.
    Read(bool),
    Stop,
}

/// Why a program cannot start or cannot continue. Addresses are bytes, as in a listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The program is empty, has half a word, or is larger than the chip's flash.
    Program,
    /// The clock is zero.
    Clock,
    /// The word at this address is no instruction of this chip.
    Instruction { at: u32 },
    /// Execution ran past the end of the program.
    Lost { at: u32 },
    /// The instruction used memory the chip does not have.
    Memory { at: u32, address: u16 },
    /// The stack left RAM.
    Stack { at: u32, sp: u16 },
    /// The program tried to rewrite its own flash, which needs a boot loader.
    SelfProgramming { at: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Program => f.write_str("The program is empty, damaged or too large for this chip"),
            Self::Clock => f.write_str("The clock frequency must be above zero"),
            Self::Instruction { at } => {
                write!(
                    f,
                    "The program reached an invalid instruction at 0x{at:x}. Was it built for another board?"
                )
            }
            Self::Lost { at } => write!(
                f,
                "The program ran past its end to 0x{at:x}. An array written out of bounds or a full stack can cause this"
            ),
            Self::Memory { at, address } => write!(
                f,
                "The instruction at 0x{at:x} used memory address 0x{address:x}, which this chip does not have. Check array bounds, pointers and free memory"
            ),
            Self::Stack { at, sp } => write!(
                f,
                "The stack left memory at 0x{sp:x} (instruction 0x{at:x}). Check for endless recursion and large local arrays"
            ),
            Self::SelfProgramming { at } => {
                write!(
                    f,
                    "The instruction at 0x{at:x} rewrites flash, which needs a boot loader and is not simulated"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Byte address of the instruction that failed, or zero for a program that cannot start.
    pub const fn at(self) -> u32 {
        match self {
            Self::Program | Self::Clock => 0,
            Self::Instruction { at }
            | Self::Lost { at }
            | Self::Memory { at, .. }
            | Self::Stack { at, .. }
            | Self::SelfProgramming { at } => at,
        }
    }
}

/// What a debugger needs to know about an instruction. Addresses and sizes are bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub word: u16,
    pub size: u32,
    /// Registers that it changes itself, one bit each.
    pub writes: u32,
    /// Where a jump or a branch leads.
    pub jump: Option<u32>,
}

/// Why `run` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The requested cycle was reached.
    Time,
    /// The next instruction has a breakpoint. Running again passes it.
    Breakpoint,
}

/// Things a program used that this simulator does not model. Results may differ from the chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gap {
    AnalogReference,
    ClockPrescaler,
    AnalogComparator,
    AsynchronousTimer,
    ExternalMemory,
    HighSpeedTimer,
    I2cTarget,
    SpiTarget,
    SynchronousSerial,
    Usb,
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AnalogReference => "The AREF pin, which is not connected",
            Self::ClockPrescaler => "Changing the CPU clock with CLKPR",
            Self::AnalogComparator => "The analog comparator",
            Self::AsynchronousTimer => "Timer 2 on its own crystal",
            Self::ExternalMemory => "External memory",
            Self::HighSpeedTimer => "Dead time, fault protection and enhanced mode of timer 4",
            Self::I2cTarget => "I2C as a target",
            Self::SpiTarget => "SPI as a target",
            Self::SynchronousSerial => "Synchronous serial",
            Self::Usb => "USB, which Serial uses on this chip",
        })
    }
}

/// Work a peripheral hands to the host between two instructions.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Event {
    Pins { port: u8, pins: Pins },
    Serial { uart: u8, byte: u8 },
    Analog { channel: u8 },
    Difference { plus: u8, minus: u8 },
    Spi { byte: u8 },
    I2c(I2c),
    Reset,
}

/// Who asked to be woken at a cycle.
pub(crate) mod slot {
    /// Before the timers: an edge captures the count of the cycle before.
    pub const EDGE: usize = 0;
    pub const TIMER: usize = 1;
    pub const SEND: usize = 7;
    pub const RECEIVE: usize = 11;
    pub const ADC: usize = 15;
    pub const SPI: usize = 16;
    pub const I2C: usize = 17;
    pub const EEPROM: usize = 18;
    pub const WATCHDOG: usize = 19;
    pub const COUNT: usize = 20;
}
pub(crate) const NEVER: u64 = u64::MAX;

/// A chip running one program.
pub struct Avr {
    chip: Chip,
    spec: &'static Spec,
    clock_hz: u32,
    code: Vec<Op>,
    /// Instructions that breakpoints replaced in `code`, by word address.
    replaced: BTreeMap<u32, Op>,
    /// The instruction loop met a breakpoint.
    stopped: bool,
    /// The breakpoint that `run` reported last, until the program is past it.
    passing: Option<u32>,
    flash: Vec<u8>,
    registers: cpu::Registers,
    /// By address: I/O registers without a model, then RAM.
    data: Box<[u8; 0x10000]>,
    map: Box<[Reg; io::REGISTERS]>,
    /// First RAM address, and distance to the last one.
    ram_start: u16,
    ram_last: u16,
    /// Extra cycles for a three-byte program counter.
    long_pc: u64,

    pc: u32,
    sp: u16,
    sreg: u8,
    /// Upper address bytes for ELPM and for EIJMP and EICALL.
    rampz: u8,
    eind: u8,
    cycle: u64,
    /// The instruction loop returns to `run` at this cycle. Zero asks for it right away.
    deadline: u64,
    fault: Option<Error>,

    /// Pending interrupts that are enabled, one bit per vector.
    irq: u64,
    /// When the I flag was last set. One more instruction runs before the next interrupt.
    enabled_at: u64,
    asleep: bool,

    due: [u64; slot::COUNT],
    next_due: u64,
    events: Vec<(u64, Event)>,
    gaps: Vec<Gap>,

    ports: [pins::Port; PORTS],
    external: pins::External,
    timers: [timer::Timer; 6],
    edges: Vec<timer::Edge>,
    prescalers: [timer::Prescaler; 3],
    uarts: [uart::Uart; 4],
    adc: adc::Adc,
    spi: bus::Spi,
    i2c: bus::I2cController,
    eeprom: system::Eeprom,
    watchdog: system::Watchdog,
    pause: Option<system::Pause>,
}

/// The instruction at a word address, and the word after it if that belongs to the instruction.
fn decode_at(flash: &[u8], at: u32) -> Op {
    let word = |at: u32| {
        let at = 2 * at as usize % flash.len();
        u16::from_le_bytes([flash[at], flash[at + 1]])
    };
    decode(word(at), word(at + 1), at, flash.len() as u32 / 2 - 1)
}

impl Avr {
    /// A chip at power-on. `program` starts at address zero, without a boot loader.
    pub fn new(chip: Chip, clock_hz: u32, program: &[u8]) -> Result<Self, Error> {
        let spec = chip.spec();
        if program.is_empty() || !program.len().is_multiple_of(2) || program.len() > spec.flash {
            return Err(Error::Program);
        }
        if clock_hz == 0 {
            return Err(Error::Clock);
        }
        let mut flash = program.to_vec();
        flash.resize(spec.flash, 0xff);
        let mut code: Vec<Op> = (0..program.len() as u32 / 2)
            .map(|at| match decode_at(&flash, at) {
                Op::Lpm { far: true, .. } if !spec.extended_flash => Op::Invalid,
                Op::Ijmp { far: true } | Op::Icall { far: true } if !spec.long_pc => Op::Invalid,
                op => op,
            })
            .collect();
        decode::mark_loops(&mut code);
        let mut avr = Self {
            chip,
            spec,
            clock_hz,
            code,
            replaced: BTreeMap::new(),
            stopped: false,
            passing: None,
            flash,
            data: vec![0; 0x10000].into_boxed_slice().try_into().expect("64 KiB"),
            registers: Default::default(),
            map: io::map(chip),
            ram_start: spec.ram_start,
            ram_last: spec.ram_end - spec.ram_start,
            long_pc: u64::from(spec.long_pc),
            pc: 0,
            sp: 0,
            sreg: 0,
            rampz: 0,
            eind: 0,
            cycle: 0,
            deadline: 0,
            fault: None,
            irq: 0,
            enabled_at: 0,
            asleep: false,
            due: [NEVER; slot::COUNT],
            next_due: NEVER,
            events: Vec::new(),
            gaps: Vec::new(),
            ports: Default::default(),
            external: Default::default(),
            timers: Default::default(),
            edges: Vec::new(),
            prescalers: Default::default(),
            uarts: Default::default(),
            adc: Default::default(),
            spi: Default::default(),
            i2c: Default::default(),
            eeprom: system::Eeprom::new(spec.eeprom),
            watchdog: Default::default(),
            pause: None,
        };
        avr.restart();
        Ok(avr)
    }

    /// Run until the cycle counter reaches `until` or the program reaches a breakpoint. The last
    /// instruction may end a little later.
    pub fn run(&mut self, host: &mut impl Host, until: u64) -> Result<Stop, Error> {
        loop {
            self.catch_up(self.cycle);
            self.report(host);
            if let Some(fault) = self.fault {
                return Err(fault);
            }
            if self.cycle >= until {
                return Ok(Stop::Time);
            }
            if self.watchdog.expired {
                self.restart();
                continue;
            }
            if self.irq != 0 && self.sreg & flag::I != 0 {
                if self.cycle > self.enabled_at {
                    self.interrupt();
                    continue;
                }
                self.deadline = self.cycle + 1;
            } else if self.asleep {
                self.cycle = self.next_due.min(until);
                continue;
            } else {
                self.deadline = until.min(self.next_due);
            }
            self.execute();
            if std::mem::take(&mut self.stopped) && !self.pass_breakpoint() {
                return Ok(Stop::Breakpoint);
            }
        }
    }

    /// Hand the queued events to the host.
    fn report(&mut self, host: &mut impl Host) {
        if self.events.is_empty() {
            return;
        }
        let mut events = std::mem::take(&mut self.events);
        for (cycle, event) in events.drain(..) {
            match event {
                Event::Pins { port, pins } => host.pins(cycle, chip::port_letter(usize::from(port)), pins),
                Event::Serial { uart, byte } => host.serial(cycle, usize::from(uart), byte),
                Event::Analog { channel } => self.adc.sample = host.analog(cycle, usize::from(channel)),
                Event::Difference { plus, minus } => {
                    let plus = host.analog(cycle, usize::from(plus));
                    let minus = host.analog(cycle, usize::from(minus));
                    self.adc.set_difference(plus, minus);
                }
                Event::Spi { byte } => self.spi.answer = host.spi(cycle, byte),
                Event::I2c(action) => self.i2c.answer = host.i2c(cycle, action),
                Event::Reset => host.reset(cycle),
            }
        }
        // Keep the allocation.
        self.events = events;
    }

    /// Queue an event and leave the instruction loop to deliver it.
    pub(crate) fn emit(&mut self, cycle: u64, event: Event) {
        self.events.push((cycle, event));
        self.deadline = 0;
    }

    /// Let every peripheral act that is due by `now`, in time order.
    pub(crate) fn catch_up(&mut self, now: u64) {
        while self.next_due <= now {
            let slot = (0..slot::COUNT).min_by_key(|&i| self.due[i]).expect("slots");
            let at = self.due[slot];
            self.due[slot] = NEVER;
            match slot {
                slot::EDGE => self.edge_due(at),
                slot::TIMER..slot::SEND => self.timer_due(slot - slot::TIMER, at),
                slot::SEND..slot::RECEIVE => self.send_due(slot - slot::SEND, at),
                slot::RECEIVE..slot::ADC => self.receive_due(slot - slot::RECEIVE, at),
                slot::ADC => self.adc_due(at),
                slot::SPI => self.spi_due(at),
                slot::I2C => self.i2c_due(at),
                slot::EEPROM => self.eeprom_due(),
                _ => self.watchdog_due(at),
            }
            self.next_due = self.due.into_iter().min().expect("slots");
        }
    }

    pub(crate) fn schedule(&mut self, slot: usize, at: u64) {
        self.due[slot] = at;
        self.next_due = self.due.into_iter().min().expect("slots");
        self.deadline = self.deadline.min(self.next_due);
    }

    /// Raise or withdraw the interrupt request of a vector.
    pub(crate) fn request(&mut self, vector: u8, on: bool) {
        let bit = 1 << vector;
        if !on {
            self.irq &= !bit;
        } else if self.irq & bit == 0 {
            self.irq |= bit;
            self.deadline = 0;
        }
    }

    /// Enter the pending interrupt with the lowest vector.
    fn interrupt(&mut self) {
        let vector = self.irq.trailing_zeros() as u8;
        if self.asleep {
            self.wake();
        }
        self.push_pc(self.pc);
        self.sreg &= !flag::I;
        self.pc = 2 * u32::from(vector);
        self.cycle += 4 + self.long_pc;
        self.acknowledge(vector);
    }

    /// Note something this simulator does not model.
    pub(crate) fn note(&mut self, gap: Gap) {
        if !self.gaps.contains(&gap) {
            self.gaps.push(gap);
        }
    }

    pub const fn chip(&self) -> Chip {
        self.chip
    }

    pub const fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    pub const fn cycle(&self) -> u64 {
        self.cycle
    }

    /// Byte address of the next instruction.
    pub const fn pc(&self) -> u32 {
        2 * self.pc
    }

    /// The stack pointer.
    pub const fn sp(&self) -> u16 {
        self.sp
    }

    /// The status register.
    pub const fn sreg(&self) -> u8 {
        self.sreg
    }

    /// Registers r0 to r31.
    pub const fn registers(&self) -> &[u8; 32] {
        &self.registers.0
    }

    pub fn ram(&self) -> &[u8] {
        &self.data[usize::from(self.spec.ram_start)..=usize::from(self.spec.ram_end)]
    }

    /// A register or a byte of RAM, by data address. Reading an I/O register can change it, so
    /// those return `None`.
    pub fn peek(&self, address: u16) -> Option<u8> {
        match self.registers.0.get(usize::from(address)) {
            Some(&register) => Some(register),
            None => self.ram().get(usize::from(address.checked_sub(self.ram_start)?)).copied(),
        }
    }

    /// The whole program memory. Unused bytes are 0xff.
    pub fn flash(&self) -> &[u8] {
        &self.flash
    }

    /// The instruction at a byte address of the program memory.
    pub fn instruction(&self, at: u32) -> Option<Instruction> {
        let bytes = self.flash.get(at as usize..at as usize + 2)?;
        let op = decode_at(&self.flash, at / 2);
        let jump = match op {
            Op::Branch { to, .. } | Op::Rjmp { to } | Op::Jmp { to } => Some(2 * to),
            _ => None,
        };
        let word = u16::from_le_bytes([bytes[0], bytes[1]]);
        Some(Instruction { word, size: 2 * op.words(), writes: op.writes(), jump })
    }

    /// Bytes of a return address on the stack, stored with the highest byte first.
    pub const fn return_size(&self) -> u16 {
        2 + self.long_pc as u16
    }

    pub fn eeprom(&self) -> &[u8] {
        &self.eeprom.bytes
    }

    /// Fill the EEPROM from address zero, for example with what an earlier run left behind.
    pub fn load_eeprom(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(self.eeprom.bytes.len());
        self.eeprom.bytes[..n].copy_from_slice(&bytes[..n]);
    }

    /// What the program used that is not modeled, in the order it was first used.
    pub fn gaps(&self) -> &[Gap] {
        &self.gaps
    }
}
