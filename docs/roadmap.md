# Roadmap

| Area | Works | Missing |
| --- | --- | --- |
| Code editor | Yes, with the [code helper](desktop.md#code-helper) for every board | Compare its errors with those of real builds on more libraries |
| Editing, libraries, wiring | Yes | Drag latency on a crowded plan is unmeasured (goal: p95 at most 16.7 ms with 100 parts and 200 wires) |
| AVR simulation | All 19 boards | |
| ESP32 simulation | All 9 profiles. S2 is a prototype | |
| ESP8266 | Builds for 3 boards | [Wiring, then uploads](#boards). No simulator is planned |
| Assistant | [Five backends](assistant.md#verified-so-far) with live replies | The other backends, larger projects |
| MCP bridge | Offline tests, a scripted client against a running window | Claude Desktop or Cursor against a running window |
| Uploads and serial | One Mega 2560, one classic ESP32. [Board settings](hardware.md#bench-status) on one ESP32-S3 | Uno, native USB, other boards. See [hardware](hardware.md) |
| Measurement | | Compare D13 of the uploaded bytes with an external instrument |
| Release | [License](decisions.md) | Third-party notices, support matrix |

## Systems

| | Linux x86-64 | Windows | macOS |
| --- | --- | --- | --- |
| Editing, wiring, circuit values, libraries, chats | Yes | Yes | Yes |
| Assistant through an API key or a local server | Yes | Yes | Yes |
| Folder choosers, buzzer sound | Yes | Yes | Yes |
| AVR builds and simulation | Yes | Yes | Yes, with Rosetta |
| Code helper | Yes | Yes | Yes |
| ESP8266 builds | Yes | Yes | Yes, with Rosetta |
| ESP32 builds and simulation | Yes | | |
| Uploads, serial monitor | Yes | | |
| Repair sessions | Yes | | |
| Command-line assistants, MCP bridge | Yes | | |

CI installs the compiler, builds sketches and simulates them on all three systems.
On Windows the window, setup, choosers, builds, simulation and sound also work
under Wine. Nobody has used SiFlux on a real Windows or Mac computer yet, and
nobody has heard its sound on a Mac. Next: a test on Windows 11, then uploads,
command-line assistants and ESP32.

## Boards

Agreed on 2026-12-24, in this order. One pull request each.

1. ESP8266 (NodeMCU, D1 mini, generic). Builds are done. Next the wiring: names such
   as D1 for GPIO5, warnings about pins that decide how it starts, and A0. Then
   uploads and serial on Linux.
2. More ESP32 boards: SuperMini, XIAO, Nano ESP32. [Settings](desktop.md#board-settings)
   for PSRAM, flash, app space and Serial are done.
3. Uploads to boards with built-in USB, first Leonardo and Micro. One approval
   covers the reset and the reconnect: only the expected device on the same USB
   port, within seconds, without a retry. Change the rule in `AGENTS.md` with it.
4. Uno R4, then Raspberry Pi Pico, without simulation. They may follow the release.
5. More boards from Arduino's signed list or a pasted URL, only to edit and build.
   Each URL needs trust once, because its packages run their own programs. They
   upload only with a tool that SiFlux already pins. For others the user saves the
   firmware file.

Before the release: a table of what works on which board, and the license notices.

## AVR simulator

[Our own simulator](avr.md) runs all AVR boards on every system. Next:

1. Compare timing with a real board.
2. Go back in time in the [debugger](avr.md#debugger), then virtual SPI and I2C
   devices.

## Our own ESP32 simulator (later)

Wanted, but postponed on 2026-12-22 until AI models are better at work this
large. The goal is to replace QEMU with our own simulator like the AVR one, so we
can add components, such as servos and distance sensors, and improve accuracy
freely.

1. Start an Arduino sketch on the ESP32-C3 (one RISC-V core) and blink. Measure
   the speed, then decide whether to go on. It may need translation to host code.
2. Match QEMU on the C3: pins, serial, ADC and live circuits.
3. Add the other chips. QEMU stays until ours passes the same tests.
4. Go beyond QEMU: measure timing and analog behavior on real boards, and offer a
   virtual network in place of the Wi-Fi driver instead of copying the radio.

Write it from Espressif's manuals and never from QEMU's source. Compare results
only. Before shipping, check whether Espressif's ROM and Wi-Fi libraries may run
outside its chips. Rough size: 10 to 20 times the AVR simulator.

## Budgets

| Measure | Target | Measured 2026-12-20 |
| --- | --- | --- |
| Warm start | < 500 ms | 52 ms |
| Idle private memory | < 40 MB | 30.1 MiB (44.6 PSS, 105.8 RSS) |
| Idle CPU | < 1% of a core | 0.067% |
| Editing | 60 Hz | Not measured on a crowded plan |

Reference machine: Core i5-13420H, Intel UHD, Hyprland Wayland. Software
rendering uses more memory. Run the ignored `*_benchmark` tests in release mode
before claiming a change in performance.

## Ideas

Measurable requirements that stay fixed during repairs, automatic search for
failing inputs, a timeline linking checks to pins and code, combined wiring and
code repairs, comparison of simulated with measured traces, on-chip debugging.
