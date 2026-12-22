//! Run a flash image and print every pin change and serial byte with its cycle.
//!
//!     trace CHIP FILE HZ CYCLES [MILLIVOLTS on every analog input]
use siflux_avr::{Avr, Chip, Host, Pins};
use std::{env, fs, process::ExitCode, time::Instant};

struct Print(f32);

impl Host for Print {
    fn pins(&mut self, cycle: u64, port: char, pins: Pins) {
        println!("pins {cycle} {port} {} {}", pins.levels, pins.outputs);
    }
    fn serial(&mut self, cycle: u64, uart: usize, byte: u8) {
        println!("serial {cycle} {uart} {byte}");
    }
    fn analog(&mut self, _cycle: u64, _channel: usize) -> f32 {
        self.0
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [chip, file, hz, cycles, rest @ ..] = &args[..] else {
        return Err("Usage: trace CHIP FILE HZ CYCLES [MILLIVOLTS]".into());
    };
    let chip = Chip::from_name(chip).ok_or("Unknown chip")?;
    let mut avr = Avr::new(chip, hz.parse()?, &fs::read(file)?)?;
    let millivolts = rest.first().map_or(Ok(0.0), |mv| mv.parse())?;
    let started = Instant::now();
    let result = if rest.is_empty() {
        avr.run(&mut (), cycles.parse()?)
    } else {
        avr.run(&mut Print(millivolts), cycles.parse()?)
    };
    let seconds = started.elapsed().as_secs_f64();
    eprintln!(
        "{} cycles in {seconds:.3} s, {:.0} times real time",
        avr.cycle(),
        avr.cycle() as f64 / f64::from(avr.clock_hz()) / seconds
    );
    for gap in avr.gaps() {
        eprintln!("Not modeled: {gap}");
    }
    result?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
