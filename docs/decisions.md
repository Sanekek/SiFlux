# Decisions

Current choices and why. Change one when there is a better answer, and update it
here.

| Topic | Decision | Reason |
| --- | --- | --- |
| Frontend | Rust with eframe 0.33.3 | One language, small binary, fits Rust 1.89 |
| Packages | One Cargo workspace. Engine, AVR simulator, wire search and desktop are separate packages | One lockfile and build folder, and the CLI builds without window-system crates |
| Systems | One `platform` module. Missing features are stand-in files that explain themselves | The compiler proves nothing half-works, and each port replaces one file |
| Verdicts | Scored only from pin traces | Firmware can claim anything over UART |
| Scorer tests | Recorded simulator traces must keep their verdicts | The scorer can change, its answers may not |
| AVR simulation | Our own simulator in `avr/`, inside the app without `unsafe` code | Works on every system without a C compiler, can pause and step, and has no code from other simulators |
| Circuit check | Solves each group of parts between the supplies on its own, in every state | Tries all states of most circuits in milliseconds, and one loose end spoils nothing else |
| Circuit values | A tab below the wiring that is always up to date, not a window to open | Problems show while you wire, and the drawing stays clean |
| Drawing of the wiring | Automatic, without a manual mode. The file lists connected pins, not paths or symbols | Paths by hand break when a part moves, and two ways to draw are twice the work |
| Ways of the wires | Our own search in `wires/` that prices length, turns and crossings for the whole drawing, not wire by wire | One wire at a time blocks the next ones. General libraries for graphs also move the parts, which belong to the user |
| Limits of parts | Only numbers with a document, typical parts by name | A made-up limit is worse than none |
| Calculations for assistants | Asked for in the reply, at most two extra requests per message, can be turned off | Works with every backend without giving it tools, and costs stay predictable |
| Mistakes of assistants | SiFlux moves and turns new parts itself, and asks once more only for wiring that is refused or has an error | Another full request for looks would cost more than it improves |
| Debugger | Reads the compiler's debug information with gimli, inside the app | GDB is GPL, bigger, and would need a protocol and another process |
| Debugger builds | A separate, less optimized build only for runs that use the debugger | Normal runs and uploads stay the same program |
| ESP32 simulation | Espressif QEMU in its own process, until [our own](roadmap.md#our-own-esp32-simulator-later) | Several chips and two CPU families are too much to rebuild for now. Contains crashes, keeps GPL code unlinked |
| Compiled cores | Kept in the tool folder for later builds, by board, options and tool versions. On an ESP32 also by the headers of the sketch | The core is most of a build and the same for every sketch. Arduino CLI has a store of its own, but it mixes up normal and debugger builds |
| Code editor | Our own view on egui, with our own colors and undo | The text field of egui slows down with long files and has no carets, folds or changes to review |
| Code helper | clangd 23.1.0 as an optional download, with a small client of our own | It knows C++ better than anything we could write. LSP crates need async or cover far more |
| Code helper's project | A private copy that joins the sketch like Arduino does | clangd cannot read `.ino` files, and it never sees settings in the user's folder |
| Trust | Projects created in SiFlux are trusted automatically; edits, libraries added here (without include warnings) and board switches keep trust. Unknown projects and external changes ask | Asking on your own new sketches or routine library adds taught people to click trust away blindly |
| Uploads by assistants | Allowed by the user for one connected board and one assistant or app. Unplugging or a failure ends that | It can then test on the real board without a question each time. After unplugging, another board or other wiring may be there |
| Questions of external apps | Each one can be turned off, for all apps at once. All are on at first | Apps choose their own names, so a list of trusted ones would promise too much. People who want no questions can have that |
| Tools | Pinned, user-installed, never bundled | Reproducible and no redistribution duties yet |
| Compiler setup | Written in Rust inside the app, from one list of pins per system | New users need no terminal, and every system shares the code |
| Compilers of other families | A folder of their own in the tool folder, with a list of its archives. They use the Arduino CLI of the AVR compiler | Each can come and go alone. The list shows whether the tools fit this version |
| Build processes | A namespace on Linux, a job on Windows, a guard process on macOS | Each ends the compiler and all it started, even when SiFlux crashes. Only Linux also cuts the network |
| File dialogs | rfd on Windows and macOS, the desktop portal on Linux | Native dialogs without unsafe code of our own |
| Board families | Boards with the same Arduino core are one `Family`. Code that depends on it uses `match` without a catch-all | The compiler then lists what a new family needs, so nothing treats it as an AVR by accident |
| Board settings | Our own list of values, checked against the core, instead of every menu that Arduino has | Each one is tested with the real compiler, and nothing else from a project file reaches a build |
| Uploads to added boards | Our AVRDUDE with values from `boards.txt` that we know. Never the commands in `platform.txt` | Any program could be behind those, with a device at hand |
| Windows AVRDUDE relay | Single-accept `127.0.0.1:0` loopback socket verified against the child PID via `GetExtendedTcpTable`, listener closed immediately | Windows has no PTYs; SiFlux keeps exclusive COM ownership and controls the reset pulse without exposing reusable paths |
| Board of a project | Saved in `siflux.json`, without paths or tools | A project builds the same on another computer |
| Untrusted projects | Not built. On Linux, Landlock also keeps trusted builds away from other files | A build runs code |
| Providers | Official clients or the user's API key | Provider terms. See [assistant](assistant.md#provider-terms) |
| API keys | The password store of the system, never a file. On Linux a small client of our own for its bus | A key beside the encrypted file protects nothing. Crates for that bus bring an async runtime or need a C library |
| HTTP | In-house blocking client over rustls with ring | Vendor SDKs need async and a newer Rust |
| MCP bridge | Off by default, Unix socket, approval per connection unless the user turns that off | The project denies listeners otherwise |
| Libraries | Read-only originals keyed by digest, copied on edit | Editing one project never changes another |
| ZIP and OpenPGP | Small strict readers instead of crates | One fixed format each, less code to audit |
| Catalog | Explicit downloads from one signed host | Fails closed if Arduino changes its key |
| GitHub downloads | Only `github.com` and the one host it redirects to | Size and SHA-256 are pinned, so another file is refused |
| Chats | 128 per project plus pinned, plain text | Owner's choice, no database |
| License | GPL-3.0-or-later | Changed versions that are distributed stay open. Fits the Apache-2.0 crates, which GPL-2.0 alone does not |
| User content | No size caps at realistic sizes, ask once instead | Owner's choice |

Declined or deferred: extending PICSimLab, AVR8js, a background daemon, a plugin
interface, browser shells, bundled SDKs and full SPICE co-simulation.

## Licenses

[THIRD-PARTY-LICENSES.txt](../THIRD-PARTY-LICENSES.txt) has the texts for all software
inside SiFlux on any system, and the About window shows them.
`python3 tools/licenses.py` writes it after a change of `Cargo.lock`. It stops at a
license that is not known to go together with the GPL, and at a package without a text.
The part about Rust's own library is `tools/licenses/rust.txt`, made by hand from the
`COPYRIGHT-library.html` of Rust 1.99.1. Compare it when a release uses another Rust.

Users download the rest themselves, so SiFlux passes none of it on:

| Component | License |
| --- | --- |
| Arduino CLI | GPL-3.0 |
| Espressif QEMU and the local patches | GPL-2.0 |
| AVRDUDE, esptool | GPL-2.0-or-later |
| Arduino AVR core, Arduino-ESP32, Arduino-ESP8266 | LGPL-2.1-or-later |
| pySerial, part of Arduino-ESP8266 | BSD-3-Clause |
| AVR, Xtensa and RISC-V GCC | GPL with runtime exceptions |
| clangd | Apache-2.0 with LLVM exceptions |
| PyGObject, libportal, ALSA utils | LGPL and GPL. Part of the system |

The logos of the [assistant icons](../rust-ui/assets/providers/LICENSE) remain
trademarks. Every download of SiFlux also needs `LICENSE`, `THIRD-PARTY-LICENSES.txt`
and a link to the source code of exactly that version.
