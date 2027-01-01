# SiFlux

A lightweight native IDE for Arduino, ESP32 and ESP8266. Write sketches, draw the
circuit, simulate both together and upload to real boards. Everything works
offline and without an account. An optional assistant can change code and
wiring, and you can undo each change.

- **Edit and build** multi-file sketches for 19 AVR, 15 ESP32 and 3 ESP8266 boards,
  with errors and completion while you type.
- **Add more boards**, such as Raspberry Pi Pico, Uno R4 or STM32, from Arduino's list
  or a link of their maker. SiFlux builds for them and saves the program as a file.
  See [what works on which board](docs/boards.md).
- **See code and wiring together.** Point at a pin in one and it lights up in the
  other.
- **Simulate** buttons, LEDs, serial and analog inputs for AVR and ESP32.
- **Inspect** pins live, measure signals in a logic analyzer and solve analog
  circuits.
- **Plot** what a sketch prints, then zoom, measure and copy it as CSV.
- **Upload and monitor** over USB. Assistants only reach a board that you allow.
- **Add libraries** per project from a folder, a `.zip` or Arduino's catalog.
- **Get help** from Codex, Claude Code, Antigravity, OpenCode, GitHub Copilot,
  a local model or your own API key, or connect an MCP client.

SiFlux is in development. See the [roadmap](docs/roadmap.md) for what is
verified.

## Start

Linux x86-64 runs everything. Windows and macOS run everything for AVR boards
(including the serial monitor and uploads) and build and upload for ESP32 and
ESP8266. ESP32 simulation still needs Linux. Windows 11 has
been verified on a real PC for editing, setup, simulation and sound; macOS
[passes CI](docs/roadmap.md#systems) but has not been tested on a real Mac yet.

### Install on Linux (x86-64)

Download a release from [GitHub Releases](https://github.com/Sanekek/SiFlux/releases):

- **Debian / Ubuntu:** `sudo apt install ./siflux-<version>-linux-x86_64.deb`
- **Fedora / openSUSE:** `sudo dnf install ./siflux-<version>-linux-x86_64.rpm`
- **Arch Linux:** `sudo pacman -U ./siflux-<version>-linux-x86_64.pkg.tar.zst`, or build
  with `makepkg -si` using [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD)
- **AppImage:** `chmod +x SiFlux-<version>-x86_64.AppImage && ./SiFlux-<version>-x86_64.AppImage`
- **Nix:** `nix run github:Sanekek/SiFlux`
- **User-local install script** (verifies `SHA256SUMS.txt` and installs to `~/.local/bin`):

```sh
curl -fsSL https://raw.githubusercontent.com/Sanekek/SiFlux/master/packaging/linux/install.sh | sh
```

For USB board uploads and the serial monitor, add your user to the serial group once and
log back in (`sudo usermod -aG dialout "$USER"` on Debian/Ubuntu/Fedora, or
`sudo usermod -aG uucp "$USER"` on Arch).

### Build from source

With Rust 1.89 or newer:

```sh
cargo run --release
```

Editing and wiring work right away. To build and simulate, open **Tools →
Compiler setup** and choose **Install compiler**. The same window offers the
compilers for ESP32 and ESP8266, and the code helper. The ESP32 simulator needs
[a separate step](docs/setup.md#esp32-tools).

Then try **Tools → RGB example** and press **F5**. A build runs code of the
project on your computer, so only trust projects that you know.

## Documentation

| Topic | |
| --- | --- |
| [Desktop guide](docs/desktop.md) | Sketchbook, shortcuts, code helper, circuits, libraries |
| [Boards](docs/boards.md) | What works on which board |
| [Simulation](docs/simulation.md) | Wiring rules, analog, limits |
| [Setup](docs/setup.md) | Toolchains, offline install, ESP32, ESP8266, more boards |
| [Assistant](docs/assistant.md) | Backends, privacy, MCP bridge |
| [Physical boards](docs/hardware.md) | Uploads, serial monitor, recovery |
| [AVR simulator](docs/avr.md) | What it models and how it is checked |
| [Architecture](docs/architecture.md) | Crates, desktop loop, engine boundary, UI test harness |
| [Testing](docs/testing.md) · [Safety](docs/safety.md) | Checks, product safety guarantees |
| [Roadmap](docs/roadmap.md) · [Decisions](docs/decisions.md) | Status, budgets, licenses |

Contributors and coding agents start with [AGENTS.md](AGENTS.md).

## License

Copyright (C) 2026-2027 Shtaruolis Oleksandr

SiFlux is free software: you can redistribute it and/or modify it under the terms
of the GNU General Public License as published by the Free Software Foundation,
either version 3 of the License, or (at your option) any later version. It comes
without any warranty. See [LICENSE](LICENSE).

The software inside SiFlux has [its own licenses](THIRD-PARTY-LICENSES.txt). **Help →
About SiFlux → Licenses** shows them too. The QEMU additions
`tools/*.inc.c` are GPL-2.0-or-later. Tools, cores and libraries that SiFlux
downloads keep [their own licenses](docs/decisions.md#licenses).
