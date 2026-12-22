# Simulation

All simulation is offline. AVR boards work on every system, ESP32 on Linux x86-64
only. A run checks firmware against models. It never proves electrical behavior,
real timing or a working board.

## What runs

| Action | AVR | ESP32 |
| --- | --- | --- |
| Live run (F5) | [Our simulator](avr.md), controls, LEDs, UART, ADC | QEMU, controls, LEDs, UART0, ADC |
| Fixed check (Shift+F5) | D13 for four virtual seconds | GPIO13 after a 500 ms boot allowance |
| Sample pins and UART | Three virtual seconds | Three seconds, host-timed |
| Analog window | Built-in solver, no firmware | Same |

The fixed check scores a 2 Hz square wave. Every full period must be within 1%
and 49–51% high, with at least five periods and no gaps. UART output never
decides a verdict. A pin trace says nothing about LED current or light.

## Boards

The [profile list](../src/boards.rs) has 19 AVR and 9 ESP32 profiles.

| AVR board | Processor | MHz |
| --- | --- | --- |
| Uno, Nano (new and old bootloader), Mini, Duemilanove | ATmega328P | 16 |
| Nano, Mini, Duemilanove | ATmega168 | 16 |
| Pro / Pro Mini | ATmega328P or ATmega168 | 16 at 5 V, 8 at 3.3 V |
| LilyPad | ATmega328P or ATmega168 | 8 |
| Fio | ATmega328P | 8 |
| Mega | ATmega2560 or ATmega1280 | 16 |
| Leonardo, Micro | ATmega32U4 | 16 |

ESP32 profiles: `esp32`, `esp32cam`, `nodemcu-32s`, `esp32doit-devkit-v1`,
`lolin32`, `esp32s2`, `esp32s3`, `esp32c3`, `esp32c6`. Nano Every, Nano 33, Uno
R4, ESP8266 and custom flash, PSRAM or partition options are unsupported.

## Digital wiring

Each contact and each LED needs its own pin. An LED needs a series resistor and
a return to ground. Shared pins and extra branches are rejected for simulation
but can still be edited and built.

| Contact goes to | Resistor from signal | Sketch mode | Open → closed |
| --- | --- | --- | --- |
| GND | None | `INPUT_PULLUP` | HIGH → LOW |
| GND | To supply | `INPUT` | HIGH → LOW |
| Supply | To GND | `INPUT` | LOW → HIGH |
| Supply | None | `INPUT_PULLDOWN` (ESP only) | LOW → HIGH |

- Supply is 5 V, or 3.3 V on ESP, Fio and the 8 MHz Pro boards.
- Classic ESP32 GPIO34–39 are input-only and need external pulls. S2 GPIO46 is
  input-only.
- A run stops when firmware drives a contact pin, leaves a contact floating or
  enables a UART on a wired RX or TX pin.
- The canvas shows levels every 10 ms. The logic analyzer records every AVR change.
- Runs stop after five minutes of wall time, pauses included. Time stopped in the
  [debugger](desktop.md#debugger) does not count.

GPIO numbers are chip pins from Arduino-ESP32 3.3.12. Check your module: pins
may be used by flash, PSRAM, USB or a camera, or missing from the header.

## Serial

| Board | Simulated UART |
| --- | --- |
| Most AVR boards | UART0 (`Serial`), both directions in circuits |
| Leonardo, Micro | UART1 (`Serial1`). USB is not simulated, so `while (!Serial)` never ends |
| ESP32 except S2 | UART0, both directions |
| ESP32-C6 | Call `Serial.setRxFIFOFull(1)` to receive single bytes at once |
| ESP32-S2 | UART0 output only |

## Analog

The Analog window solves DC and transient circuits up to 96 nets and 2,048
samples with a three-second budget. It uses ideal supplies, 25 Ω pin drivers, a
30 kΩ pull-up, 0.7 V diodes and fixed-step backward Euler. Sharp edges can be
missed. Fuses open at once without a thermal model. LED brightness and sound
pressure are not modeled.

Live ADC feeds the solver into firmware reads. It supports 16 inputs, 24 nets
and 12 controls at 100 µs steps.

| | AVR | ESP32 |
| --- | --- | --- |
| Range | 0 V to supply. DEFAULT and INTERNAL references | Ideal 0–3.3 V |
| Bits | 10 | 12, S2 13 |
| Not modeled | EXTERNAL reference, loading, feedback from outputs | Calibration, attenuation, `analogReadMilliVolts()`, continuous mode |

Wire a pin and choose **Use ADC** to switch an ESP pin to analog. ESP32-C3
GPIO5 (ADC2) works only in the Analog window because the installed driver blocks
it.

| ESP32 family | ADC1 | ADC2 |
| --- | --- | --- |
| Classic | GPIO36–39 → 0–3, 32–35 → 4–7 | 4, 0, 2, 15, 13, 12, 14, 27, 25, 26 → 0–9 |
| S2, S3 | GPIO1–10 → 0–9 | GPIO11–20 → 0–9 |
| C3 | GPIO0–4 → 0–4 | GPIO5 → 0 |
| C6 | GPIO0–6 → 0–6 | None |

Sound uses the system `/usr/bin/aplay`. Simulation continues without it.

## Pin inspector and logic analyzer

The inspector lists expected pin modes while you design and sampled levels
during a run. Star a pin to watch it. Its wiring checks are advice and never
change whether a run is allowed.

The analyzer shows up to eight signals with cursors, triggers and CSV or VCD
export. AVR runs record changes in CPU cycles.
**HOST** captures (ESP) use computer time and
may miss changes, so they give no pulse timing. Captures hold 65,536 records and
are marked incomplete on overflow.

## Known model limits

- **AVR**: follows the datasheets but has not been compared with a board. No
  devices are attached to SPI and I2C. **Not simulated** in the run view names
  other missing features a sketch used.
- **ESP32**: virtual time does not predict hardware timing. Pin routing, Wi-Fi,
  Bluetooth, PSRAM and cameras are not modeled.
- **ESP32-S2** is a local prototype that uses an S3 CPU model. Unsupported code
  can stall or mislead.
