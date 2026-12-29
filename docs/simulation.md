# Simulation

All simulation is offline. AVR and ESP32 boards work on Linux x86-64, Windows
x86-64 and macOS (Apple Silicon). A run checks firmware against models. It never
proves electrical behavior, real timing or a working board.

Contents: [What runs](#what-runs) · [Boards](#boards) · [Digital wiring](#digital-wiring) · [Serial](#serial) · [Circuit tab](#circuit-tab) · [Pin inspector and logic analyzer](#pin-inspector-and-logic-analyzer) · [Known model limits](#known-model-limits)

## What runs

| Action | AVR | ESP32 |
| --- | --- | --- |
| Live run (F5) | [Our simulator](avr.md), controls, LEDs, UART, ADC | QEMU, controls, LEDs, UART0, ADC |
| Fixed check (Shift+F5) | D13 for four virtual seconds | GPIO13 after a 500 ms boot allowance |
| [Circuit tab](#circuit-tab) | Built-in solver, no firmware | Same |

Without wiring, the fixed check needs a board on which pin 13 of a sketch is GPIO13.
The [small ESP32 boards](#small-esp32-boards) have none. Add wiring there, or use a
live run.

The fixed check scores a 2 Hz square wave. Every full period must be within 1%
and 49–51% high, with at least five periods and no gaps. UART output never
decides a verdict. A pin trace says nothing about LED current or light.

## Boards

All AVR and ESP32 boards that SiFlux knows have a simulator. ESP8266 boards only have
wiring and circuit values, and boards that you add have neither.
[What works on which board](boards.md) lists them all.

The [settings of a board](desktop.md#board-settings) do not reach the simulator.
It always has the standard flash of the board, no PSRAM and Serial on UART0. Only the
Nano ESP32 has its 8 MB of PSRAM. App space stays if it fits into that flash.
Otherwise a program gets 3 MB.

### Small ESP32 boards

The wiring of these boards only offers the pins at their edge, with the names that
are printed there. As on [ESP8266 boards](#esp8266-pins), the GPIO numbers stand next
to them, both work in the pin search, and the saved project has the GPIO number.

| Board | Printed names |
| --- | --- |
| ESP32-C3 SuperMini | GPIO numbers |
| ESP32-C6 SuperMini | GPIO numbers. RX is GPIO17, TX is GPIO16 |
| Seeed XIAO ESP32-C3, C6, S3 | D0 to D10. The GPIO behind each differs between the three |
| Arduino Nano ESP32 | D0 to D13, A0 to A7. RX is D0, TX is D1 |

- On a **Nano ESP32** the numbers in a sketch are those of the board: `13` is D13,
  which is GPIO48. Names such as `D13` and `A0` work on every board that prints them.
- `Serial` goes to USB and never to a pin. The one at RX and TX is `Serial0`. The
  simulator has no USB, so there `Serial` comes out of UART0. It takes the pins RX and
  TX as soon as a sketch uses it, so parts on them only work on the real board.
- The wiring of the C6 SuperMini has no GPIO12 and GPIO13. They carry its USB.
- The simulator skips the light show with which a Nano ESP32 starts.
- XIAO ESP32-S3 Sense and Plus have the same pins at the edge. SiFlux does not know
  the additional ones, and uses 8 of the 16 MB of flash of a Plus.
- SuperMini boards come from several makers. Compare the pins with yours.

### ESP8266 pins

The wiring shows the names that NodeMCU and D1 mini print beside their pins, and
the GPIO numbers of the chip next to them. Both work in the pin search and in
assistant replies. The saved project has the GPIO number. The bare module has
numbers only, as printed on it.

| D0 | D1 | D2 | D3 | D4 | D5 | D6 | D7 | D8 | RX | TX |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| GPIO16 | 5 | 4 | 0 | 2 | 14 | 12 | 13 | 15 | 3 | 1 |

Sketches have these names too, but for NodeMCU they call RX and TX `D9` and `D10`.

- The chip reads GPIO0, GPIO2 and GPIO15 when it starts. GPIO0 and GPIO2 must be
  HIGH, GPIO15 LOW, and nothing may hold GPIO1 (Serial TX) LOW. The
  [circuit check](#circuit-check) warns about parts that can pull them the other way.
  It does not check pins without a wire: a bare module needs a resistor from GPIO15 to
  GND, unless it has one inside.
- On NodeMCU and D1 mini a button from GPIO15 to GND always reads LOW, because the
  resistor of the board is stronger than the pull-up of the chip.
- GPIO6 to GPIO11 belong to the flash memory. The wiring does not offer them.
- A0 is the only analog input. The chip measures 0 to 1 V. NodeMCU and D1 mini
  have a divider before it, so there A0 reads 0 to 3.2 V and takes 3.3 V.
- GPIO16 has no interrupts and no pull-up, but a pull-down (`INPUT_PULLDOWN_16`).

## Digital wiring

Each contact and each LED needs its own pin. An LED needs a series resistor and
a return to ground. Shared pins and extra branches are rejected for simulation
but can still be edited and built.

| Contact goes to | Resistor from signal | Sketch mode | Open → closed |
| --- | --- | --- | --- |
| GND | None | `INPUT_PULLUP` | HIGH → LOW |
| GND | To supply | `INPUT` | HIGH → LOW |
| Supply | To GND | `INPUT` | LOW → HIGH |
| Supply | None | `INPUT_PULLDOWN` (ESP32), `INPUT_PULLDOWN_16` (GPIO16 of ESP8266) | LOW → HIGH |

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

### Start states

Every part that you can change during a run has a start state. Open
**Parts**, select the part and set it below the list: open or closed, clear or detecting, or a level with a
minimum and a maximum. Live runs and the Circuit tab begin there, and
**Restart** goes back to it. The circuit file keeps only states that differ from
the usual open, 50%, 25 °C or 50 cm.

- Minimum and maximum limit the slider in the Circuit tab and on analog
  inputs. A digital input has two states, so it only asks whether the start is
  past the middle: 50%, or 25 °C for a thermistor.
- On ESP32 a switch or button reaches its start state one simulated second after
  power-on, so `setup()` can still read it as open. Sensors, potentiometers and
  slide switches between supply and GND are right from the beginning.

### Sensors and switches

| Part | On a digital pin | In the solver |
| --- | --- | --- |
| Limit, reed, tilt switch | Like a switch | 0.01 Ω or open |
| Slide switch | C to 1 or 2, across supply and GND or from one side | Same |
| Thermistor | Hot pulls to its other end | NTC, B = 3950, value at 25 °C |
| Moisture sensor | LOW when wet | Supply when dry, 0 V when wet |
| Water sensor | HIGH when wet | 0 V when dry, supply when wet |
| Motion, touch sensor | HIGH when on | 1 kΩ to supply or GND |
| Obstacle sensor | LOW when on | Same |

Sensors need VCC and GND and drive their pin, so use `INPUT`. The ESP32
simulator can stop a run that uses an internal pull on such a pin. Percentages
are relative, not lux or soil moisture. Warm-up, hold times and noise are not
modeled.

### Servos and distance sensors

AVR boards only. Both parts work with pulses of microseconds, which the ESP32
simulator gets wrong: servo libraries for ESP32 use its LEDC timer, whose pulses
never reach a simulated pin, and inputs change only every 10 ms, which is 170 cm
of distance. A run on an ESP32 board says so and does not start.

Connect VCC to the supply of the board's logic or a battery of that voltage, and
each signal to its own digital pin.

- **Servo**: pulses of 544 to 2,400 µs turn the arm from 0° to 180°, like the
  Arduino `Servo` library, at 60° in 0.12 s. The arm stands at 90° until the first
  pulse. Pulses outside 400 to 2,600 µs or less than 4 ms apart, such as
  `analogWrite()`, show **Not a servo signal** and leave the arm where it is. Load,
  current and continuous rotation are not modeled.
- **Distance sensor** (HC-SR04): a HIGH of 10 µs on TRIG starts a measurement, and
  450 µs later ECHO is HIGH for 58.3 µs per cm (343 m/s). A trigger during an echo
  is ignored. Drag its slider during a run, from 2 to 400 cm. Every measurement
  gets an echo: missed echoes, noise, temperature and the angle of the target are
  not modeled.
- In the Circuit tab both are at rest: 1 kΩ from VCC to GND, 10 kΩ on SIG and
  TRIG, and ECHO held LOW. It shows their supply voltage but no current, because
  a servo can take far more than this when it moves. Give it its own supply.

### LED matrices

AVR boards with 5 V only. A run on an ESP32 or a 3.3 V board says so and does not
start. The part is a grid of FC-16 modules: 8×8 red LEDs with a MAX7219 each.
**Tools → LED matrix example** scrolls a text without a library.

Its size is rows x columns, so `1x4` is the usual row of four and `2x4` two of them,
with up to 32 modules. Data enters on the right, where the pins are, and runs to the
left. With several rows, **Order** says how the next one is connected, and the canvas
numbers the modules in the order of the data:

| Order | Next row | For example |
| --- | --- | --- |
| Straight | Starts on the right again, all modules upright | MD_MAXPanel, `zigzag` in ESPHome |
| Snake | Starts where the last one ends, upside down | MD_Parola with `PA_FLIP_UD` and `PA_FLIP_LR`, `snake` in ESPHome |

Both start with the bottom row, as MD_Parola and MD_MAXPanel do, or with the top row.
Some guides call straight rows zig-zag, after the wire from the end of a row to the
start of the next.

**Custom…** is for any other shape. Drag the modules to where they are on your desk and
click those that are sideways or upside down. A run then shows the picture in this shape,
so you can see whether your sketch has the order and the turns of your modules right. The
pins stay on the right, beside module 0. A project saves such a shape as a map:

```json
"MATRIX1": {"grid": ". 4> . . / 3 2 1 0"}
```

Rows are from top to bottom. A number is a module in the order of the data, from 0, and
a dot is an empty place. After the number, `>`, `v` or `<` says that the top of the
module points right, down or left.

With **Free placement**, modules can also stand between the rows and columns. They still
snap to each other when they are close, and never overlap. Such a shape is saved as a list
in the order of the data, with x,y from the top left and 96 for the side of a module:
`"300,0 192,24> 0,0"`. Dark lines on the canvas are the cables between modules that do not
touch. They only show the order.

Connect VCC to 5V, GND to GND, and CLK, CS and DIN to digital pins. Any three work
with `shiftOut()`. For the SPI library, CLK goes to SCK and DIN to MOSI: D13 and D11
on an Uno, D52 and D51 on a Mega. Several displays can share CLK and DIN, each with
its own CS. A series resistor or a pull-up on these lines is fine.

- The canvas shows every LED with its brightness, and the pin inspector what the
  chips do: shut down, display test, fewer than 8 rows, decoded digits. It also names
  common mistakes, such as SPI on other pins, a CS that never rises and commands for
  too few modules.
- The current is an estimate of 40 mA for each LED while it is on, with the usual
  resistor of 10 kΩ. A module with all LEDs at full brightness needs about 0.3 A.
  Above 0.5 A for the whole display it warns that USB gives less.
- Colors and brightness on the screen are not measured. Other modules can be wired in
  another order, so their text may be mirrored or turned. Wires to DOUT, the time
  limits of the chip and voltage drops along the row are not modeled.
- In the Circuit tab a display is at rest: it shows the supply voltage without a
  current, and warns outside 4 to 5.5 V.

### OLED displays

AVR boards only. A run on an ESP32 says so and does not start. The part is the usual
module of 128×64 dots with an SSD1306 on I2C, and text is upright with the pins above it.
**Tools → OLED example** shows a text and counts seconds without an extra library.

Connect VCC to 5V or 3V3, GND to GND, and SDA and SCL to the I2C pins of the board:

| Board | SDA | SCL |
| --- | --- | --- |
| Uno, Nano, Pro, Mini, LilyPad and other small boards | A4 | A5 |
| Mega 2560, Mega 1280 | D20 | D21 |
| Leonardo, Micro | D2 | D3 |

The module has its own pull-ups. More of them do no harm. Its address is 0x3C or 0x3D,
as chosen in its properties. Boards that print 0x78 have 0x3C, and those with 0x7A have
0x3D. Several displays can share the wires, each with its own address. Two with the same
one show the same picture.

- The canvas shows every dot. Contrast, inverse picture, the three ways to fill the
  memory, start line, offset, flipping and scrolling work as in the datasheet.
- The pin inspector says what the display does and names common mistakes: another
  address, software I2C, never turned on, no charge pump, and a sketch for 128×32 dots.
- The memory starts with noise, as no reset in the datasheet clears it. Clear the display
  before you turn it on.
- Sketches need the Wire library, or another one that uses the I2C hardware. In U8g2 that
  is a constructor with `HW_I2C`. Tried with Adafruit SSD1306 2.5.18 and U8g2 2.36.19.
- Colors and brightness on the screen are estimates, and so is the speed of scrolling. It
  moves to the side that its command names while text is upright. No current is shown.
- Displays with an SH1106, SPI or other sizes are not modeled.
- In the Circuit tab a display is at rest: it shows the supply voltage without a
  current, and warns outside 3.3 to 5 V.

### LCD displays

AVR boards with 5 V only. The part is an LCD1602: two lines of 16 characters with an
I2C adapter on the back. **Tools → LCD example** shows a text with a heart and counts
seconds without an extra library.

Connect VCC to 5V, GND to GND, and SDA and SCL to the same [I2C pins](#oled-displays) as
an OLED display. Both kinds can share the wires, each with its own address. The address
is 0x27, or 0x3F for adapters with a PCF8574A. Solder bridges on the adapter change it to
others from 0x20 to 0x27 and 0x38 to 0x3F, which you can type in the properties.

- Text, custom characters, cursor, blinking, scrolling and the backlight work as in the
  datasheets of the HD44780U and the PCF8574. Letters have the dots of the usual ROM with
  the code A00, where `\` is ¥ and `~` is an arrow. Others have Cyrillic or European
  letters instead of the Japanese ones.
- Before its setup, the first line shows a row of boxes, as a real one does.
- The pin inspector says what the display does and names common mistakes: another
  address, no `init()`, no `backlight()`, a setup for one line, a text right after
  `createChar()`, and commands that come while it still clears itself.
- Sketches need the Wire library, or another one that uses it. Tried with
  LiquidCrystal I2C 1.1.2 and hd44780 1.3.2, which finds the address itself.
- The contrast is always right. A real display that shows nothing may only need a turn of
  the screw on its adapter. Colors are estimates, and no current is shown.
- Displays with four lines or without an adapter are not modeled.
- In the Circuit tab a display is at rest: it shows the supply voltage without a
  current, and warns outside 4.5 to 5.5 V.

### Relays, motors and RGB LEDs

- A relay is a module with a driver: HIGH on IN connects COM to NO, otherwise COM
  touches NC. It switches at once.
- Everything behind its contacts is a separate load circuit, fed by a battery or
  a supply pin. GPIO pins, buttons and sensors are rejected there. The solver
  checks it with the relays off, each one on and all on, and refuses shorts above
  10 A and LEDs above 100 mA. During a run it shows the steady state, and fuses
  that open stay open until the next run.
- A motor is its winding resistance and turns above about 1 V. Speed, stall
  current and voltage spikes are not modeled. No pin can power one directly.
- An RGB LED has a common cathode and needs a pin and a resistor for each color in
  use. Colors light separately. PWM brightness and mixing are not shown.
- Zener diodes work in the Circuit tab, on analog inputs and behind relays.

## Serial

| Board | Simulated UART |
| --- | --- |
| Most AVR boards | UART0 (`Serial`), both directions in circuits |
| Leonardo, Micro | UART1 (`Serial1`). USB is not simulated, so `while (!Serial)` never ends |
| ESP32 except S2 | UART0, both directions |
| ESP32-C6 | Call `Serial.setRxFIFOFull(1)` to receive single bytes at once |
| ESP32-S2 | UART0 output only |

## Circuit tab

The Circuit tab beside **Build output** shows what every pin and part takes while
you wire, without a sketch or a build. Its title counts the errors and warnings,
also while another tab is open. **Tools → Circuit values** opens it.

- **Values** has a row for each pin and its parts. A resistor and an LED in series
  take the same current, so they share the row of their pin. Several ways from one
  pin have a row each, below their sum. Rows with a problem come first.
- **Outputs** are on the left. Switch a pin LOW or HIGH and see what it takes now,
  the highest load over all states and how much of its limit that is. The pale
  part of a bar is the highest load. Without a documented limit there is no bar.
- **Inputs** are on the right, or below in a narrow panel. Close a switch or move
  a slider and see what the pin reads. Between HIGH and LOW it is unclear.
- **Pin modes** are in the menu with the arrow: an output, an input or its pull-up.
  An output has a switch for LOW and HIGH beside it.
  Modes and states change the calculation only, not the circuit file. Outputs
  start HIGH, parts at their [start state](#start-states).
- **The line at the bottom** says what the worst problem is. **Select** a row to
  mark it in the wiring and read its path, voltages, limits and their document
  there. Selecting a part or pin in the wiring finds its row. While the tab is
  open, parts with a problem have a red or amber frame.
- **Repairs** such as **Use 150 Ω** or **Connect to GND** are beside that line and
  change the wiring in one step that **Undo** takes back. **Use pull-up** only
  changes the calculation: use `INPUT_PULLUP` in the sketch.
- **Ask** puts the problem into the chat without sending it.
- **Over time** plots a voltage or current after power-on, with the same switches
  beside it. A pin can pulse there too. Drag in the plot to read a value.

A plot covers up to 96 nets and 2,048 samples with a three-second budget. It uses
fixed-step backward Euler, so sharp edges can be missed.

The solver has ideal supplies, 25 Ω pin drivers, 30 kΩ pull-ups (45 kΩ on ESP32, 50 kΩ on ESP8266)
and 0.7 V diodes (Schottky 0.3 V). NodeMCU and D1 mini add their own resistors:
12 kΩ to 3V3 at GPIO0 and GPIO2, 12 kΩ to GND at GPIO15, and 320 kΩ to GND at A0.
Fuses open at once without a thermal model. LED brightness and sound pressure are
not modeled.

### Circuit check

The tab, the bar above changed wiring and [assistants](assistant.md#calculated-circuits) share
one check, `desktop::analog::Bench`. It has `values` for one state and `check` for
every state that the circuit can reach, and the circuit may be unfinished.

- **States.** Pins that switch something are tried LOW and HIGH, contacts open and
  closed, and sliders at five positions of their range. The wiring decides what a
  pin is for, not the sketch. Parts that share only GND or a supply are checked
  apart. A group with more than 1,024 states is sampled, and `complete` is false.
- **Start-up** of an ESP8266 is one more case: every pin is an input, and the pins
  that [decide how it starts](#esp8266-pins) must have the right level.
- **Lines** say which parts belong to which pin. Parts in series share one.
- **Loose ends** are listed. Everything else keeps its values, and a voltage that
  nothing sets has none.
- **Findings** name the state that causes them, the limit and its document. A repair
  is suggested only if the same check finds that it works.

Results are calculated with ideal parts at steady state. They miss inrush, PWM,
heat from neighbors, tolerances and what the board itself uses, so they never
prove that a circuit is safe.

| Limit | Recommended | Maximum | Document |
| --- | --- | --- | --- |
| AVR pin at 5 V, at 3.3 V | 20 mA, 10 mA | 40 mA | Chip datasheet, Arduino pinouts |
| All AVR pins, each direction | | 200 mA | Chip datasheet |
| ESP32 pin | 20 mA | 40 mA out, 28 mA in | Chip datasheet |
| All ESP32 pins | | 1.2 A, S2 1.8, S3 1.5, C3 and C6 1 | Chip datasheet |
| ESP8266 pin | | 12 mA | Chip datasheet |
| Voltage at a pin | GND to supply | 0.5 V beyond, ESP32 and ESP8266 0.3 V | Chip datasheet |
| A0 of NodeMCU and D1 mini, of a bare ESP8266 | | 3.3 V, 1 V | Schematics of the boards, chip datasheet |
| 3V3 of Uno, Nano, Mega, Leonardo, Micro, Duemilanove | | 50 mA | Arduino pinouts |
| 5V of the same boards | 500 mA | | USB 2.0 |
| LED, RGB LED | 20 mA | 30 mA, 25 mA | Kingbright WP7113, WP154A4 |
| LED backwards | | 5 V | Kingbright WP7113 |
| Diode, Schottky diode | | 1 A, 50 V and 20 V backwards | Vishay 1N4001, 1N5817 |
| Resistor, photoresistor, Zener diode | | 0.25 W, 0.1 W, 0.5 W | Yageo CFR-25, GL5528, Vishay BZX55 |
| Potentiometer | | Current of 0.5 W over its whole track | Bourns 3362 |
| Pushbutton, relay contact | | 50 mA, 10 A | Omron B3F, Songle SRD-05VDC |

Your parts may differ. Thermistors, buzzers, motors and other switches have no
limit here, because their datasheets disagree too much. The lower limits for
groups of AVR pins are not checked either.

### Live ADC

Live ADC feeds the solver into firmware reads. It supports 16 inputs, 24 nets
and 12 controls at 100 µs steps.

| | AVR | ESP32 |
| --- | --- | --- |
| Range | 0 V to supply. DEFAULT and INTERNAL references | Ideal 0–3.3 V |
| Bits | 10 | 12, S2 13 |
| Not modeled | EXTERNAL reference, loading, feedback from outputs | Calibration, attenuation, `analogReadMilliVolts()`, continuous mode |

Wire a pin and choose **Use ADC** to switch an ESP pin to analog. ESP32-C3
GPIO5 (ADC2) works only in the Circuit tab because the installed driver blocks
it.

| ESP32 family | ADC1 | ADC2 |
| --- | --- | --- |
| Classic | GPIO36–39 → 0–3, 32–35 → 4–7 | 4, 0, 2, 15, 13, 12, 14, 27, 25, 26 → 0–9 |
| S2, S3 | GPIO1–10 → 0–9 | GPIO11–20 → 0–9 |
| C3 | GPIO0–4 → 0–4 | GPIO5 → 0 |
| C6 | GPIO0–6 → 0–6 | None |

Sound uses the system `/usr/bin/aplay`. Simulation continues without it.

## Pin inspector and logic analyzer

The inspector lists expected pin modes while you design, and during a run puts
live controls and pin states in one compact list: drag an analog bar horizontally
to adjust a sensor or potentiometer, click an input button to latch or toggle it,
and click any pin to inspect its wiring net, exact ADC code or open it in the
logic analyzer. While it is open, a click on a part or wire in the circuit shows its
pin there. Only the start of a run opens it by itself. Power rails, internal nets and unwired pins stay tucked at the
bottom unless opened or searched. Its wiring checks are advice and never change
whether a run is allowed.

**Logic analyzer** draws the signals of a run below each other, voltages as lines
from 0 to 5 V. A signal has the color of its wire in the circuit. Without a wire,
outputs are teal and inputs blue. The strip above them is the whole run.
Pins that never changed stand in one line at the bottom.

| To | Do this |
| --- | --- |
| Read a pulse | Point at it. The time axis shows its length, period and rate |
| Pause, or go back to live | Space |
| Look back | Drag, or click the strip |
| Follow the run again | Drag or zoom out to the right edge, or double-click |
| Zoom | Scroll, or choose the time at the top. F shows the whole run |
| Measure time | Shift + drag. It snaps to edges, and Esc removes it |
| Go to the next change | Shift + → or ←, for the signal under the pointer |
| Pause when a signal changes | Click its name, then **Pause at next rise** or **fall** |
| Hide a signal, or show a pin from the bottom line | Click its name |
| Use the signals elsewhere | **⋯ → Save view as CSV** or **VCD** |

Where pulses are too close to tell apart, a brighter color means more time on.
An export holds the signals and the time on screen, or the measured time, and goes
to `Signal captures` in the sketchbook.

AVR runs record every change in CPU cycles. ESP32 runs look at the pins in
computer time and may miss changes, so the analyzer says so and shows no pulse
timing for them. It keeps the last 500,000 changes. When there are more, the
busiest signal loses its oldest ones first.

## Known model limits

- **AVR**: follows the datasheets but has not been compared with a board. On SPI
  there are only [LED matrices](#led-matrices), which send nothing back, and on I2C
  only [OLED](#oled-displays) and [LCD displays](#lcd-displays). The logic analyzer does
  not show what the SPI and I2C controllers send, only their pins at rest.
  **Not simulated** in the run view names other missing features a sketch used.
- **ESP32**: virtual time does not predict hardware timing. Pin routing, Wi-Fi,
  Bluetooth, PSRAM and cameras are not modeled.
- **ESP32-S2** is a local prototype that uses an S3 CPU model. Unsupported code
  can stall or mislead.
