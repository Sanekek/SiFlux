//! Parts that follow the pins of a run cycle by cycle: hobby servos, HC-SR04 distance sensors and
//! displays.
use super::{
    Result,
    clock::Target,
    display::Picture,
    i2c::{Bus, Chip},
    lcd::Lcd,
    matrix::Matrix,
    oled::Oled,
};
use crate::{
    design::{Handle, handle},
    desktop::{Device, I2cDisplay, Panel, Reading, Signal},
};
use siflux_avr::{Avr, I2c, Pin};
use std::collections::BTreeMap;

/// Pulse lengths in microseconds that the Arduino Servo library sends for 0° and 180°.
const SERVO_ENDS: [f64; 2] = [544., 2400.];
/// Pulses that a servo still takes for a position, and the shortest time between two of them.
const SERVO_PULSE: [f64; 2] = [400., 2600.];
const SERVO_PERIOD: f64 = 4000.;
/// A small servo turns 60° in 0.12 s.
const SERVO_SPEED: f64 = 500.;

/// The datasheet asks for 10 µs. This leaves room for code that writes the port directly.
const TRIGGER: f64 = 9.;
/// From the end of the trigger to the start of the echo, while the sensor sends its burst.
const BURST: f64 = 450.;
/// There and back at 343 m/s, in microseconds per centimeter.
const ROUND_TRIP: f64 = 2e4 / 343.;
/// A run looks for triggers this often, which is soon enough to answer in time.
const LOOK: f64 = 200.;

/// Since when the sketch holds a pin high.
#[derive(Default)]
struct Pulse(Option<u64>);

impl Pulse {
    /// The start of a pulse that just ended.
    fn follow(&mut self, cycle: u64, high: bool) -> Option<u64> {
        if high {
            self.0.get_or_insert(cycle);
            return None;
        }
        self.0.take()
    }
}

struct Servo {
    id: String,
    pin: u8,
    pulse: Pulse,
    /// When the last pulse began.
    before: Option<u64>,
    signal: Signal,
    target: f64,
    degrees: f64,
}

struct DistanceSensor {
    id: String,
    trigger: u8,
    echo: Pin,
    pulse: Pulse,
    signal: Signal,
    centimeters: f64,
    /// When the echo begins, or ends.
    edge: Option<(u64, bool)>,
}

pub(super) struct Devices {
    /// Cycles per microsecond.
    rate: f64,
    /// The Arduino pins where the SPI controller sends data and clock.
    spi: [u8; 2],
    servos: Vec<Servo>,
    sensors: Vec<DistanceSensor>,
    matrices: Vec<(String, Matrix)>,
    i2c: Bus,
}

impl Devices {
    pub fn new(target: Target, plan: &Panel) -> Self {
        let pins: Vec<_> = Pin::list(target.pins()).collect();
        let (mut servos, mut sensors, mut matrices) = (vec![], vec![], vec![]);
        let mut i2c = Bus::default();
        for (id, device) in &plan.devices {
            let (id, pulse, signal) = (id.clone(), Pulse::default(), Signal::default());
            match *device {
                // An arm can stand anywhere before the first pulse. The middle is as good as any.
                Device::Servo { signal: pin } => {
                    servos.push(Servo { id, pin, pulse, before: None, signal, target: 90., degrees: 90. });
                }
                Device::DistanceSensor { trigger, echo, start } => sensors.push(DistanceSensor {
                    id,
                    trigger,
                    echo: pins[usize::from(echo)],
                    pulse,
                    signal,
                    centimeters: start.into(),
                    edge: None,
                }),
                Device::LedMatrix { clock, select, data, ref grid } => {
                    matrices
                        .push((id, Matrix::new([clock, select, data], grid.places().len(), target.clock.hz())));
                }
                Device::I2c { clock, display, .. } => {
                    let hz = target.clock.hz();
                    let (address, chip): (_, Box<dyn Chip>) = match display {
                        I2cDisplay::Oled(address) => (address, Box::new(Oled::new(hz))),
                        I2cDisplay::Lcd(address) => (address, Box::new(Lcd::new(hz))),
                    };
                    i2c.add(id, address.0, clock, chip);
                }
            }
        }
        let number =
            |pin: Pin| pins.iter().position(|other| *other == pin).expect("every board has SPI pins") as u8;
        let spi = target.chip.spi_outputs().map(number);
        Self { rate: target.clock.hz() as f64 / 1e6, spi, servos, sensors, matrices, i2c }
    }

    pub fn is_empty(&self) -> bool {
        self.servos.is_empty() && self.sensors.is_empty() && self.matrices.is_empty() && self.i2c.is_empty()
    }

    fn cycles(&self, microseconds: f64) -> u64 {
        (microseconds * self.rate).round() as u64
    }

    /// Take the distances out of the positions of all sliders.
    pub fn place(&mut self, positions: &mut BTreeMap<String, u16>) -> Result<()> {
        let Some(Handle::Level { low, high, .. }) = handle("Distance sensor") else { return Ok(()) };
        for sensor in &mut self.sensors {
            if let Some(position) = positions.remove(&sensor.id) {
                let centimeters = f64::from(low) + f64::from(position) / 10.;
                if centimeters > high.into() {
                    return Err(format!("Set {} between {low} and {high} cm", sensor.id).into());
                }
                sensor.centimeters = centimeters;
            }
        }
        Ok(())
    }

    /// Hold every echo pin low.
    pub fn connect(&self, avr: &mut Avr) {
        self.sensors.iter().for_each(|sensor| avr.drive(sensor.echo, Some(false)));
    }

    /// The sketch now drives these pins high and those low.
    pub fn follow(&mut self, cycle: u64, high: u128, low: u128) {
        let microseconds = |cycles: u64| cycles as f64 / self.rate;
        for (_, matrix) in &mut self.matrices {
            matrix.follow(cycle, high);
        }
        self.i2c.follow(low);
        for servo in &mut self.servos {
            let Some(start) = servo.pulse.follow(cycle, high >> servo.pin & 1 != 0) else { continue };
            let length = microseconds(cycle - start);
            let often = servo.before.replace(start).is_some_and(|b| microseconds(start - b) < SERVO_PERIOD);
            if often || !(SERVO_PULSE[0]..=SERVO_PULSE[1]).contains(&length) {
                servo.signal = Signal::Bad(length as f32);
            } else {
                servo.signal = Signal::Good(length as f32);
                let share = (length - SERVO_ENDS[0]) / (SERVO_ENDS[1] - SERVO_ENDS[0]);
                servo.target = 180. * share.clamp(0., 1.);
            }
        }
        for sensor in &mut self.sensors {
            let Some(start) = sensor.pulse.follow(cycle, high >> sensor.trigger & 1 != 0) else { continue };
            let length = microseconds(cycle - start);
            // A sensor that still waits for its echo ignores the pin.
            if sensor.edge.is_some() {
                continue;
            }
            if length < TRIGGER {
                sensor.signal = Signal::Bad(length as f32);
            } else {
                sensor.signal = Signal::Good(length as f32);
                sensor.edge = Some((cycle + (BURST * self.rate) as u64, true));
            }
        }
    }

    /// The SPI controller sends a byte while the sketch drives these pins.
    pub fn spi(&mut self, outputs: u128, byte: u8) {
        if self.spi.iter().all(|pin| outputs >> pin & 1 != 0) {
            self.matrices.iter_mut().for_each(|(_, matrix)| matrix.spi(self.spi, byte));
        }
    }

    /// The I2C controller did something, and a part may answer.
    pub fn i2c(&mut self, cycle: u64, action: I2c) -> Option<u8> {
        self.i2c.act(cycle, action)
    }

    /// The cycle at which a run has to return so that no echo is late.
    pub fn next(&self, cycle: u64) -> u64 {
        let look = cycle + self.cycles(LOOK);
        self.sensors.iter().map(|sensor| sensor.edge.map_or(look, |(at, _)| at)).min().unwrap_or(u64::MAX)
    }

    /// Start and end the echoes that are due.
    pub fn answer(&mut self, avr: &mut Avr) {
        for sensor in &mut self.sensors {
            if let Some((at, high)) = sensor.edge
                && at <= avr.cycle()
            {
                avr.drive(sensor.echo, Some(high));
                let length = (sensor.centimeters * ROUND_TRIP * self.rate).round() as u64;
                sensor.edge = high.then_some((avr.cycle() + length, false));
            }
        }
    }

    /// Turn the arms towards their positions.
    pub fn turn(&mut self, seconds: f64) {
        for servo in &mut self.servos {
            let step = SERVO_SPEED * seconds;
            servo.degrees += (servo.target - servo.degrees).clamp(-step, step);
        }
    }

    /// What the displays show at this moment.
    pub fn pictures(&mut self, cycle: u64) -> BTreeMap<String, Picture> {
        let matrices =
            self.matrices.iter_mut().map(|(id, matrix)| (id.clone(), Picture::Matrix(matrix.picture(cycle))));
        matrices.chain(self.i2c.pictures(cycle)).collect()
    }

    pub fn readings(&self) -> BTreeMap<String, Reading> {
        let servos = self.servos.iter().map(|s| (&s.id, s.signal, s.degrees as f32));
        let sensors = self.sensors.iter().map(|s| (&s.id, s.signal, 0.));
        servos.chain(sensors).map(|(id, signal, degrees)| (id.clone(), Reading { signal, degrees })).collect()
    }
}

#[cfg(test)]
mod tests;
