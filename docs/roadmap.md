# Roadmap

| Area | Works | Missing |
| --- | --- | --- |
| Code editor | Yes, with the [code helper](desktop.md#code-helper) for every board | Compare its errors with those of real builds on more libraries |
| Editing, libraries, wiring | Yes | Drag latency with 100 parts and 200 wires on a slower computer (goal: p95 at most 16.7 ms). `wiring_render_benchmark` measures it |
| AVR simulation | All 19 boards | |
| ESP32 simulation | All 15 boards. S2 is a prototype | |
| ESP8266 | Builds, wiring, circuit values and uploads for 3 boards | No simulator is planned |
| [Added boards](setup.md#more-boards) | Builds, code helper, saved programs and [uploads to many AVR boards](hardware.md#added-boards). Builds tried with Uno R4 WiFi, Pico, Teensy 4.1, Nucleo-64, Feather M0, CH32V003, Pro Micro and MiniCore | Uploads to other boards. No program has run on a real board. Real-board tests on Linux only so far |
| Assistant | [Five backends](assistant.md#verified-so-far) with live replies | The other backends, larger projects, an [upload](assistant.md#uploads) to a real board |
| MCP bridge | Offline tests, a scripted client against a running window | Claude Desktop or Cursor against a running window |
| Uploads and serial | One each of Uno, Nano, Mega 2560, NodeMCU, classic ESP32 and ESP32-S3. See [bench status](hardware.md#bench-status) | Leonardo, Micro, small ESP32 boards, D1 mini, other boards. See [hardware](hardware.md) |
| Measurement | | Compare D13 of the uploaded bytes with an external instrument |
| Release | [Licenses](decisions.md#licenses), [what works on which board](boards.md), tag-triggered Linux, Windows and macOS release drafts | First published pre-release, code signing |

## Systems

| | Linux x86-64 | Windows | macOS |
| --- | --- | --- | --- |
| Editing, wiring, circuit values, libraries, chats | Yes | Yes | Yes |
| Assistant through an API key or a local server | Yes | Yes | Yes |
| Folder choosers, buzzer sound | Yes | Yes | Yes |
| AVR builds and simulation | Yes | Yes | Yes, with Rosetta |
| Code helper | Yes | Yes | Yes |
| ESP8266 builds | Yes | Yes | Yes, with Rosetta |
| ESP32 builds | Yes | Yes | Yes |
| ESP32 simulation | Yes | Yes | Yes |
| USB port list, serial monitor | Yes | Yes | Yes |
| Uploads | Yes | Yes | Yes (ESP8266 with Rosetta) |
| Repair sessions | Yes | | |
| MCP bridge (external apps) | Yes | Yes | Yes |
| Command-line assistants | Yes | Codex, Claude Code | Codex, Claude Code |

CI installs the compiler, builds sketches and simulates them on all three systems.
On Windows 11 the window, compiler setup, AVR builds and simulation, wiring,
saving and buzzer sound have been verified on a real PC. USB port discovery, the
serial monitor, the MCP bridge for external apps, ESP32 simulation, AVR, ESP32
and ESP8266 builds and uploads (including pinned AVRDUDE and ESP32 QEMU in
Compiler setup), macOS Seatbelt build sandboxing, and Codex and Claude Code
command-line assistants are implemented on Windows and macOS, awaiting
real-PC/board testing. Nobody has used SiFlux on a real Mac yet, and nobody has
heard its sound on a Mac. Next: real-PC/board verification on Windows and macOS.

## Boards

Agreed on 2026-12-24, in this order. One pull request each.

1. ESP8266 (NodeMCU, D1 mini, generic). Builds, [wiring](simulation.md#esp8266-pins)
   and [uploads](hardware.md#esp8266) are done and tested on a NodeMCU. A D1 mini and a module are missing.
2. [Small ESP32 boards](simulation.md#small-esp32-boards) (SuperMini, XIAO, Nano ESP32)
   are done. A test on real boards is missing.
3. [Boards from Arduino's signed list or a link](setup.md#more-boards), without
   simulation, are done, with uploads to AVR boards. Missing: copying `.uf2` files to the
   drive of a board, and ESP32 boards of other makers with the pinned esptool.
4. Uno R4, then Raspberry Pi Pico, with uploads but without simulation. They may
   follow the release, as both can already be added.

## AVR simulator

[Our own simulator](avr.md) runs all AVR boards on every system. Next:

1. Go back in time in the [debugger](avr.md#debugger).

Its timing was [compared with a real Uno](bench-log.md).

## Our own ESP32 simulator (later)

Wanted, but postponed on 2026-12-22 until AI models are better at work this
large. The goal is to replace QEMU with our own simulator like the AVR one, so we
can add components, such as servos and displays, and improve accuracy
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
