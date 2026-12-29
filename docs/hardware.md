# Physical boards

Only a person at the desktop can upload or open a port, or allow an assistant to
[upload](assistant.md#uploads) to one board. The CLI cannot. Port discovery,
the serial monitor, and AVR and ESP32 uploads work on Linux, Windows and macOS;
ESP8266 uploads need Linux for now.

Contents: [Rules the code enforces](#rules-the-code-enforces) · [Upload](#upload) · [Serial monitor](#serial-monitor) · [Bench status](#bench-status)

## Rules the code enforces

- Listing ports reads sysfs on Linux, SetupAPI/CfgMgr32 on Windows and IOKit on
  macOS. It never opens or probes a device, and it does not prove which board is
  attached.
- Opening a port can reset the board. Each monitor or upload approval is used
  once and expires after 30 seconds.
- Monitor and upload share one per-device lock and exclusive port access
  (`TIOCEXCL` on Linux and macOS, non-shared open on Windows). A port that is
  already in use is refused. Close other serial tools first. On Windows,
  AVRDUDE and esptool reach the held COM port through a single-accept loopback
  relay on `127.0.0.1` verified against the child process tree. On macOS,
  cross-process locking is per serial port and does not scan existing holders.
- An upload binds the exact board, USB device, image hashes and flash regions.
  Any change needs a new review. Stored build trust never skips it.
- After a disconnect nothing reopens and nothing retries. Many boards have the same
  USB chip, so SiFlux forgets the port: check which board it is and choose its port
  again. A board stays chosen only if its USB serial number is its own (12 characters
  or more).
- One exception: a board with built-in USB disconnects when it restarts for an upload.
  The same approval lets the upload go on once, only with the expected device on the
  same USB port within 5 seconds. The review and the status line say so. Its port stays
  chosen if the board comes back there within 5 seconds after the upload.
- What you allow belongs to one assistant, one USB connection of one board and the open
  project. For an external app it also belongs to one connection of the app. It is never
  saved. Each upload still gets its own review and an approval that is used once, and goes
  ahead only if the board is still on that connection. After the restart of a board with
  built-in USB, the new connection counts, if it is on the same USB port.
- **External apps → Upload to a board → Allow** is saved and covers all external apps and
  projects. It counts only for the port that is chosen in the toolbar, with the same review for
  each upload. After a failed upload, or if you stopped one, SiFlux waits for a click.
- The assistant's upload needs a build of the project as it is now, a simulation without
  an error where there is a simulator, and a circuit without an exceeded limit. That
  simulation is one that SiFlux ran for an assistant. SiFlux then opens the port to read only,
  and only the assistant that uploaded gets what the board printed.
- A failure after the uploader starts leaves the flash state **uncertain**.

**Preferences → Boards → Ask before upload and serial** shows the target and
hashes before every connection.

## Upload

Choose a USB port in the toolbar and press **Upload** (Ctrl+U).

| Boards | Tool | Writes | Time limit |
| --- | --- | --- | --- |
| AVR, all 19 boards and many [added ones](#added-boards) | AVRDUDE 8.0.0-arduino1 | Application flash only | 120 s, 1 s more per 1 KB, and the time on the cable |
| ESP32, all 15 boards | esptool 5.3.1 | Bootloader, partitions, OTA data, application | 360 s, and 1 s more per 8 KB |
| NodeMCU, D1 mini, generic ESP8266 | esptool 3.0, part of Arduino-ESP8266 | One file from the start of the flash | 360 s, and 1 s more per 8 KB |

The review lists the [board settings](desktop.md#board-settings) that differ from
the standard. SiFlux checks the flash size and the room for the program in the
firmware, but cannot tell which module is on the board.

There is no chip erase. A verified upload means the tool compared the flash. It
is not an independent readback or a measurement.

### AVR boards that do not answer

SiFlux then says so and has written nothing.

- **Nano:** many boards, mostly clones, have an older bootloader. Choose **ATmega328P
  (Old Bootloader)** as the processor. If that one does not answer, choose
  **ATmega328P**.
- Take parts off RX and TX (D0 and D1). The upload uses these pins.
- Check the board and its processor in the board chooser.

### ESP8266

NodeMCU and D1 mini switch to upload mode by themselves. SiFlux then asks the chip
for its type. If it does not answer or is another one, nothing is written and the
board starts its old sketch again.

- **It does not answer.** NodeMCU: hold **FLASH**, upload again and release it when
  the upload says **Flashing**. D1 mini: connect D3 to GND, press **RESET** and upload
  again. Then remove the wire.
- Parts on D3 (GPIO0), D4 (GPIO2), D8 (GPIO15), RX or TX can prevent uploads. The
  [circuit check](simulation.md#circuit-check) warns about the first three. Take them
  off for the upload if it fails.
- **A module without a board** needs a USB-UART adapter for 3.3 V. Connect GPIO0 to
  GND and restart the module, then upload. Afterwards disconnect GPIO0 and restart
  it. SiFlux says so unless the module starts the sketch itself.
- When it starts, the chip says why in the Serial monitor at **74880** baud. At other
  speeds this looks like random characters.

### Built-in USB

Some boards have no USB-UART chip on the port. The main chip answers itself.

| Board | Port in SiFlux | How an upload starts |
| --- | --- | --- |
| Leonardo, Micro | **Arduino Leonardo**, **Arduino Micro** | The board restarts into its bootloader and comes back as another USB device |
| ESP32-S3, C3, C6, also on SuperMini, XIAO and Nano ESP32 | **ESP32 built-in USB** (`303a:1001`) | SiFlux switches the chip to upload mode and compares its type with the program. It usually stays connected |
| ESP32-S2 | Not supported | Use the port of its USB-UART chip |

- An ESP32 does not answer or has no port: hold **BOOT**, press **RESET** and
  release BOOT. Then choose its port and upload. SiFlux says when the board needs
  another RESET to start the sketch.
- **A new Nano ESP32 or XIAO ESP32-S3** may show up as **Arduino Nano ESP32** or
  **Seeed XIAO ESP32-S3**. That port belongs to the sketch on it, which SiFlux cannot
  ask for an upload. Switch the board to upload mode by hand once. Later uploads need
  no buttons.
- **Upload mode of a Nano ESP32:** connect B1 to GND, press **RST** and disconnect B1
  again. Its RGB LED turns green. SiFlux leaves Arduino's recovery program on the
  board, so pressing RST twice still brings it back to the Arduino IDE.
- A Leonardo or Micro does not come back: upload again and press **RESET** a second
  later. If it has no port, build first. Then press RESET, choose the port of its
  bootloader and upload, all within 8 seconds.
- The Serial monitor stays empty if the [Serial setting](desktop.md#board-settings)
  of an ESP32 names the other port. The review and the monitor point that out.
- After an upload the port of a Leonardo or Micro closes and opens again. Connect
  the Serial monitor once it is back.

### Added boards

[Boards that you added](setup.md#more-boards) have **Upload** (Ctrl+U) if they are AVR
boards with a serial or USB bootloader that SiFlux knows:

| Bootloader | Protocol | Examples |
| --- | --- | --- |
| Optiboot and older ones | `arduino` | SparkFun RedBoard, Adafruit Metro |
| Of a Mega | `wiring` | SparkFun Mega Pro |
| Caterina | `avr109` | SparkFun Pro Micro, Adafruit Feather 32u4 |
| Urboot | `urclock` | MiniCore, MightyCore, MegaCore |

- SiFlux reads the chip, protocol, speed, size and USB numbers from the files of the
  board and uses its own AVRDUDE. It never runs the upload commands of the makers. The
  review, the approval and the other rules above are the same.
- Settings count. **No bootloader** in MiniCore, or a speed of 125000 or 250000 baud,
  leaves only the file.
- The EEPROM stays as it is.
- **Urboot:** AVRDUDE changes the start of the program so that a reset runs the
  bootloader, and clears the last page below it. The flash then differs from the
  hash in the review in these places. AVRDUDE compares what it wrote.
- **Board with built-in USB:** SiFlux only takes the USB numbers in the files of the
  board. A Pro Micro from another maker often has the bootloader of a Leonardo. Choose
  **Arduino Leonardo** for it.

All other boards have **Save file** (Ctrl+U) instead. It builds the sketch and offers
every file that the build made, the usual one first. Boards with **Upload** have it as
**Save program…** in the menu.

| File | How it gets on the board |
| --- | --- |
| `.uf2` | Start the board in upload mode, on a Pico by holding **BOOTSEL** while you connect it. Copy the file to the drive that appears |
| `.hex`, `.bin`, `.dfu`, `.zip` | With the program that the maker of the board has for it |

The Serial monitor works with these boards too, if they show up as a USB port.

If SiFlux closes during an upload, the next start removes its temporary files
and shows **Upload interrupted**. **Acknowledge** only clears that warning. Then
refresh the ports, identify the board and upload a known-good build.

## Serial monitor

- Read-only unless you allow sending. One pending send of 1–255 bytes.
- The last 1 MiB is kept. Older bytes are counted as omitted.
- What a USB-UART chip received before the monitor opened is dropped. It is old and
  was often sent at another speed.
- An Uno, Nano or Mega with 16 MHz cannot make 230400, 460800 and 921600 baud. Use
  115200, 250000, 500000 or 1000000.
- **RX exceeded baud rate** means more bytes arrived than the baud rate allows.
  A tested CP2102 repeated old records on open. Check record numbers before
  trusting counts, or let the sketch send only on request, as in the
  [capture sketch](../fixtures/bench/esp32-capture.ino).

## Bench status

Details, hashes and run IDs are in the [bench log](bench-log.md).

| Board | Passed | Open |
| --- | --- | --- |
| Mega 2560, CH341 | Verified uploads up to 251 KB, wrong processor, two-way serial, D13 seen blinking | GUI run, D13 measurement |
| Uno, CH340 | Verified uploads up to the full flash, wrong boards, cancel, unplug, two-way serial at 14 speeds, GUI run | An Uno with Arduino's own USB chip |
| Nano, ATmega328P with the new bootloader, CH340 | Verified uploads, two-way serial, D13 seen blinking | GUI run, old bootloader, ATmega168 |
| ESP32-D0WD-V3, CP2102 | Verified uploads, two-way serial, handoff, cancel, unplug, crash recovery | Exact PCB revision, independent readback |
| ESP32-S3-WROOM-1 N16R8, built-in USB | Verified uploads, wrong boards, cancel, two-way serial, GUI run. PSRAM, flash and app space [settings](desktop.md#board-settings) | Reconnect and unplug during an upload, a USB-UART chip, 32 MB and OPI flash, QSPI PSRAM |
| SuperMini, XIAO, Nano ESP32 | Builds and simulation only | Everything on a real board |
| Leonardo, Micro | AVRDUDE against a simulated bootloader | Everything on a real board |
| ESP8266: NodeMCU, FT232R | Verified uploads, wrong boards, cancel, two-way serial, LED seen blinking | GUI run, unplug during an upload |
| ESP8266: D1 mini, module on an adapter | Their settings on the NodeMCU | Everything on such a board |
| Added AVR boards | AVRDUDE against simulated bootloaders, for each protocol | Everything on a real board |

The [bench sketches](../fixtures/bench) reproduce these runs on unwired boards.
Tests for locks, denial, relays and fake uploaders need no hardware:

```sh
cargo test --workspace --offline desktop::ports
cargo test --workspace --offline upload
```
