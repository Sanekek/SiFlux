# SiFlux

A lightweight native IDE for Arduino and ESP32. Write sketches, draw the
circuit, simulate both together and upload to real boards. Everything works
offline and without an account. An optional assistant can propose code and
wiring changes for you to review.

- **Edit and build** multi-file sketches for 19 AVR and 9 ESP32 boards, with
  errors and completion while you type.
- **See code and wiring together.** Point at a pin in one and it lights up in the
  other.
- **Simulate** buttons, LEDs, serial and analog inputs for AVR and ESP32.
- **Inspect** pins live, measure signals in a logic analyzer and solve analog
  circuits.
- **Plot** what a sketch prints, then zoom, measure and copy it as CSV.
- **Upload and monitor** over USB, with explicit approval each time.
- **Add libraries** per project from a folder, a `.zip` or Arduino's catalog.
- **Get help** from Codex, Claude Code, Antigravity, OpenCode, a local model or
  your own API key, or connect an MCP client.

SiFlux is in development. See the [roadmap](docs/roadmap.md) for what is
verified. No license has been chosen yet, so do not redistribute it.

## Start

Linux x86-64 runs everything. Windows and macOS run everything for AVR boards
except uploads and the serial monitor. Their
[tests pass](docs/roadmap.md#systems), but nobody has used the app there yet.
With Rust 1.89 or newer:

```sh
cargo run --release
```

Editing and wiring work right away. To build and simulate, open **Tools →
Compiler setup** and choose **Install compiler**. The same window offers the
code helper. ESP32 needs [a separate step](docs/setup.md#esp32-tools).

Then try **Tools → RGB example** and press **F5**. Builds run without a sandbox,
so only trust code you have read.

## Documentation

| Topic | |
| --- | --- |
| [Desktop guide](docs/desktop.md) | Sketchbook, shortcuts, code helper, circuits, libraries |
| [Simulation](docs/simulation.md) | Boards, wiring rules, analog, limits |
| [Setup](docs/setup.md) | Toolchains, offline install, ESP32 |
| [Assistant](docs/assistant.md) | Backends, privacy, MCP bridge |
| [Physical boards](docs/hardware.md) | Uploads, serial monitor, recovery |
| [Command line](docs/cli.md) | `embedded-lab`, scoring, repair sessions |
| [AVR simulator](docs/avr.md) | What it models and how it is checked |
| [Roadmap](docs/roadmap.md) · [Decisions](docs/decisions.md) | Status, budgets, licenses |

Contributors and coding agents start with [AGENTS.md](AGENTS.md).
