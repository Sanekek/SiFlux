# AVR simulator

`avr/` is a Rust library without dependencies that runs AVR programs. It is
written from the Microchip datasheets and the AVR instruction set manual. The
desktop does not use it yet, see [roadmap](roadmap.md#avr-simulator).

Never copy or translate code from simavr or another GPL simulator into it. Do not
read their sources while working on it. Comparing results is fine.

## Model

| Part | Modeled |
| --- | --- |
| Chips | ATmega168, 328P, 1280, 2560, 32U4 |
| CPU | Every instruction, flag and cycle. Interrupt latency, nesting and priority |
| Pins | Direction, pull-ups, outside drive, input delay, INTn and pin-change interrupts |
| Timers 0–5 | All modes, prescalers, compare outputs, input capture, clock pins |
| UART | Frame shape on TX, line-speed input, two-byte buffer with overrun |
| ADC | Conversion time, references, differential inputs, triggers from timers 0 and 1 |
| EEPROM, SPI and I2C controllers | Unlock sequence, timing and status codes. The host plays the devices |
| Watchdog, sleep | Interrupt and reset modes. Sleep stops the clocks that the chip stops |

The program starts at address zero without a boot loader. After a watchdog reset
the watchdog is off, as Arduino's boot loader leaves it.

`Avr::gaps()` names every feature a program used that is not modeled: timer 4 of
the 32U4 (PWM on D6, D9, D10 and D13), USB, `CLKPR`, the analog comparator, timer 2
on a crystal, external memory, synchronous serial, and SPI or I2C as a target.
SPI and I2C waveforms do not appear on the pins. A bad instruction, a jump out of the
program and memory the chip does not have stop the run with an explanation.

## How it is checked

- Unit tests compare small programs with values from the datasheets.
- `python3 tests/avr.py` compares it with simavr 1.7: 400,000 random instructions
  on each of three chips must leave the same registers, flags, memory and cycle
  count, and Arduino sketches must give the same pins and text.
- Neither proves that it behaves like a chip. That needs a board.

Known differences from simavr, each following the datasheet:

| | Here | simavr 1.7 |
| --- | --- | --- |
| 2.5 V on a 5 V reference | 512 | 511 |
| Serial speed | 10 bits per 8N1 byte | 11 bits |
| EEPROM write | 3.4 ms | Immediate |
| Compare flag of a timer started at 0 with OCR 0 | Set | Clear |

## Speed

Print a trace, or only the speed without the last argument:

```sh
cargo run --release -p siflux-avr --example trace -- atmega328p flash.bin 16000000 160000000 2500
```

On 2026-12-22 a blink and an arithmetic sketch ran 4.5 and 6 times faster than in
the simavr worker the desktop uses. Empty delay loops are skipped, with exact time.
