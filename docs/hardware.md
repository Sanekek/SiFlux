# Physical boards

Only a person at the desktop can upload or open a port. Assistants, MCP clients
and the CLI cannot. Linux only.

## Rules the code enforces

- Listing ports reads sysfs only. It never opens or probes a device, and it does
  not prove which board is attached.
- Opening a port can reset the board. Each monitor or upload approval is used
  once and expires after 30 seconds.
- Monitor and upload share one per-device lock and `TIOCEXCL`. A port that is
  already in use is refused. Close other serial tools first.
- An upload binds the exact board, USB device, image hashes and flash regions.
  Any change needs a new review. Stored build trust never skips it.
- After a disconnect nothing reopens and nothing retries. Identify the board
  again before continuing.
- A failure after the uploader starts leaves the flash state **uncertain**.

**Preferences → Confirm before physical upload & serial** shows the target and
hashes before every connection.

## Upload

Choose a USB port in the toolbar and press **Upload** (Ctrl+U).

| Boards | Tool | Writes | Time limit |
| --- | --- | --- | --- |
| Serial-bootloader AVR | AVRDUDE 8.0.0-arduino1 | Application flash only | 120 s |
| Nine ESP32 profiles | esptool 5.3.1 | Bootloader, partitions, OTA data, application | 360 s, and 1 s more per 8 KB |

The review lists the [board settings](desktop.md#board-settings) that differ from
the standard. SiFlux checks the flash size and the room for the program in the
firmware, but cannot tell which module is on the board. Uploads need a USB-UART
chip, also when Serial goes to built-in USB.

There is no chip erase. A verified upload means the tool compared the flash. It
is not an independent readback or a measurement. Leonardo, Micro and native USB
ports are not supported or not qualified.

If SiFlux closes during an upload, the next start removes its temporary files
and shows **Upload interrupted**. **Acknowledge** only clears that warning. Then
refresh the ports, identify the board and upload a known-good build.

## Serial monitor

- Read-only unless you allow sending. One pending send of 1–255 bytes.
- The last 1 MiB is kept. Older bytes are counted as omitted.
- **RX exceeded baud rate** means more bytes arrived than the baud rate allows.
  A tested CP2102 repeated old records on open. Check record numbers before
  trusting counts, or let the sketch send only on request, as in the
  [capture sketch](../fixtures/bench/esp32-capture.ino).

## Bench status

Details, hashes and run IDs are in the [bench log](bench-log.md).

| Board | Passed | Open |
| --- | --- | --- |
| Mega 2560, CH341 | One verified upload and serial marker | GUI run, D13 measurement |
| ESP32-D0WD-V3, CP2102 | Verified uploads, two-way serial, handoff, cancel, unplug, crash recovery | Exact PCB revision, independent readback |
| ESP32-S3-WROOM-1 N16R8, built-in USB | PSRAM, flash and app space [settings](desktop.md#board-settings) | Uploads from the app, a USB-UART chip, 32 MB and OPI flash, QSPI PSRAM |
| Uno | | Everything |

The [bench sketches](../fixtures/bench) reproduce these runs on unwired boards.
Tests for locks, denial, relays and fake uploaders need no hardware:

```sh
cargo test --workspace --offline desktop::ports
cargo test --workspace --offline upload
```
