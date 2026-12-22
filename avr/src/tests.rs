//! Checks against the datasheets with small programs, and against simavr as a second opinion.
use super::*;

mod assembler;
mod breakpoints;
mod instructions;
mod oracle;
mod peripherals;
mod timers;

use assembler::*;

/// Everything the chip told its host.
#[derive(Default)]
struct Log {
    /// Cycle, port, levels and outputs.
    pins: Vec<(u64, char, u8, u8)>,
    serial: Vec<(u64, u8)>,
    /// Answer on every ADC channel, by number.
    millivolts: Vec<f32>,
    sampled: Vec<(u64, usize)>,
    spi: Vec<u8>,
    /// An SPI device that answers with the inverted byte. Without it the line stays low.
    inverter: bool,
    i2c: Vec<I2c>,
    /// The one I2C address that answers, with the byte it returns.
    device: Option<(u8, u8)>,
    addressed: bool,
    resets: Vec<u64>,
}

impl Host for Log {
    fn pins(&mut self, cycle: u64, port: char, pins: Pins) {
        self.pins.push((cycle, port, pins.levels, pins.outputs));
    }
    fn serial(&mut self, cycle: u64, _uart: usize, byte: u8) {
        self.serial.push((cycle, byte));
    }
    fn analog(&mut self, cycle: u64, channel: usize) -> f32 {
        self.sampled.push((cycle, channel));
        self.millivolts.get(channel).copied().unwrap_or(0.0)
    }
    fn spi(&mut self, _cycle: u64, byte: u8) -> u8 {
        self.spi.push(byte);
        if self.inverter { !byte } else { 0 }
    }
    fn i2c(&mut self, _cycle: u64, action: I2c) -> Option<u8> {
        self.i2c.push(action);
        let (address, byte) = self.device?;
        match action {
            I2c::Address(a, _) => self.addressed = a == address,
            I2c::Stop => self.addressed = false,
            _ => {}
        }
        self.addressed.then_some(byte)
    }
    fn reset(&mut self, cycle: u64) {
        self.resets.push(cycle);
    }
}

impl Log {
    /// When the level of a pin changed, and to what.
    fn edges(&self, pin: Pin) -> Vec<(u64, bool)> {
        let mut edges: Vec<(u64, bool)> = Vec::new();
        for &(cycle, port, levels, _) in &self.pins {
            let high = levels & pin.mask() != 0;
            if port == pin.port && edges.last().map_or(high, |&(_, last)| last != high) {
                edges.push((cycle, high));
            }
        }
        edges
    }
}

const HZ: u32 = 16_000_000;

fn load(chip: Chip, words: &[u16]) -> Avr {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    Avr::new(chip, HZ, &bytes).expect("a valid program")
}

/// Run a program on an Uno's chip.
fn run(words: &[u16], cycles: u64) -> (Avr, Log) {
    let (mut avr, mut log) = (load(Chip::Atmega328p, words), Log::default());
    avr.run(&mut log, cycles).expect("the program runs");
    (avr, log)
}

/// Jump over the interrupt vectors to `main`. Each vector in `handlers` jumps to its code, which
/// follows the main program.
fn with_vectors(main: &[u16], handlers: &[(u16, &[u16])]) -> Vec<u16> {
    const FIRST: u16 = 0x80;
    let mut words = vec![NOP; usize::from(FIRST)];
    (words[0], words[1]) = (0x940c, FIRST);
    words.extend(main);
    for (vector, code) in handlers {
        let at = usize::from(2 * vector);
        (words[at], words[at + 1]) = (0x940c, words.len() as u16);
        words.extend(*code);
    }
    words
}
