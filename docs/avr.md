# AVR simulator

`avr/` is a Rust library without dependencies that runs AVR programs. It is
written from the Microchip datasheets and the AVR instruction set manual. The
desktop and the command line run it through `src/live/avr.rs`, which connects the
circuit, the panel and serial.

Never copy or translate code from simavr or another GPL simulator into it. Do not
read their sources while working on it. Comparing results is fine.

## Model

| Part | Modeled |
| --- | --- |
| Chips | ATmega168, 328P, 1280, 2560, 32U4 |
| CPU | Every instruction, flag and cycle. Interrupt latency, nesting and priority |
| Pins | Direction, pull-ups, outside drive, input delay, INTn and pin-change interrupts |
| Timers 0–5 | All modes, prescalers, compare outputs, input capture with its noise canceler, clock pins |
| UART | Frame shape on TX, line-speed input, two-byte buffer with overrun |
| Timer 4 of the 32U4 | PLL clock, 10-bit compare, complementary and six-output PWM |
| ADC | Conversion time, references, differential inputs, triggers from timers |
| EEPROM, SPI and I2C controllers | Unlock sequence, timing and status codes. The host plays the devices |
| Watchdog, sleep | Interrupt and reset modes. Sleep stops the clocks that the chip stops |

The program starts at address zero without a boot loader. After a watchdog reset
the watchdog is off, as Arduino's boot loader leaves it.

`Avr::gaps()` names every feature a program used that is not modeled, and the app
shows it as **Not simulated**: USB, `CLKPR`, the AREF pin, dead time, fault
protection and enhanced mode of timer 4, the analog comparator, timer 2 on a
crystal, external memory, synchronous serial, and SPI or I2C as a target. SPI and
I2C waveforms do not appear on the pins. Without an SPI device the sketch reads the
level of MISO: 255 with its pull-up on, 0 without. A bad instruction, a jump out of the
program and memory the chip does not have stop the run with an explanation.

## Debugger

`src/live/debug.rs` stops a live run at lines, steps and reads variables. The
[desktop guide](desktop.md#debugger) says how to use it.

- The library stops the chip before an instruction (`Avr::set_breakpoints`). A step
  is a set of temporary breakpoints and a check of the stack depth. Time does not
  pass while the sketch is stopped, so timers, serial and `millis()` go on as if
  nothing happened.
- Lines, variables and the call stack come from the debug information of the ELF
  file (`symbols.rs`, `stack.rs`, `values.rs`).
- A run with the debugger has its own build: `-Og` without link-time optimization,
  forward propagation and inlining. Otherwise the compiler moves code to other
  lines and loses variables. It is bigger and a little slower, never goes to a
  board, and code that depends on exact instruction timing can behave differently.
  Every other run and upload uses the normal build.
- Never show a wrong value. This compiler does not notice every register it reuses,
  so `values.rs` checks the instructions in between and shows **not available**
  when in doubt.

`fixtures/debugger/` has the sketch that the tests stop and its build script.

## How it is checked

- Unit tests compare small programs with values from the datasheets.
- `python3 tests/avr.py` compares it with simavr 1.7, which nothing else uses:
  400,000 random instructions on each of three chips must leave the same
  registers, flags, memory and cycle count, and Arduino sketches must give the
  same pins and text. Set `SIMAVR_ARCHIVE` to the
  [simavr 1.7 source](https://github.com/buserror/simavr/archive/refs/tags/v1.7.tar.gz).
- Neither proves that it behaves like a chip. That needs a board. On 2026-12-25 an
  Uno and the simulator ran the same sketch, `fixtures/bench/uno-capture.ino`, and
  printed the same text. The chip settled two details:
  `ICR1` can be written in every mode, and an edge on a capture or clock pin counts
  two cycles after the pin changed.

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
simavr. Empty delay loops are skipped, with exact time. A live Uno run in the app
uses about 4% of a core.
