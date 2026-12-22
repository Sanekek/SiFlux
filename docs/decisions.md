# Decisions

Current choices and why. Change one when there is a better answer, and update it
here.

| Topic | Decision | Reason |
| --- | --- | --- |
| Frontend | Rust with eframe 0.33.3 | One language, small binary, fits Rust 1.89 |
| Packages | One Cargo workspace. Engine, AVR simulator and desktop are separate packages | One lockfile and build folder, and the CLI builds without window-system crates |
| Systems | One `platform` module. Missing features are stand-in files that explain themselves | The compiler proves nothing half-works, and each port replaces one file |
| Verdicts | Scored only from pin traces | Firmware can claim anything over UART |
| Scorer tests | Recorded simulator traces must keep their verdicts | The scorer can change, its answers may not |
| Simulator workers | Built from `tools/*.c` into folders named by source hash | An outdated worker is never used |
| Simulators | Separate processes: simavr 1.7, Espressif QEMU | Contains crashes, keeps GPL code unlinked |
| AVR simulation | Our own simulator in `avr/`, replacing simavr | Works on every system without a C compiler, can pause and step, and has no GPL code |
| ESP32 simulation | Stays on Espressif QEMU | Several chips, two CPU families and closed radio code are too much to rebuild |
| Tools | Pinned, user-installed, never bundled | Reproducible and no redistribution duties yet |
| Untrusted projects | Not built. No sandbox exists | A build runs code |
| Providers | Official clients or the user's API key | Provider terms. See [assistant](assistant.md#provider-terms) |
| HTTP | In-house blocking client over rustls with ring | Vendor SDKs need async and a newer Rust |
| MCP bridge | Off by default, Unix socket, approval per connection | The project denies listeners otherwise |
| Libraries | Read-only originals keyed by digest, copied on edit | Editing one project never changes another |
| ZIP and OpenPGP | Small strict readers instead of crates | One fixed format each, less code to audit |
| Catalog | Explicit downloads from one signed host | Fails closed if Arduino changes its key |
| Chats | 128 per project plus pinned, plain text | Owner's choice, no database |
| User content | No size caps at realistic sizes, ask once instead | Owner's choice |

Declined or deferred: extending PICSimLab, AVR8js, a background daemon, a plugin
interface, browser shells, bundled SDKs and full SPICE co-simulation.

## Open question

- Which license should SiFlux use? None is chosen, so nothing may be
  distributed yet.

## Licenses to review before any release

| Component | License |
| --- | --- |
| Arduino CLI, simavr | GPL-3.0 (simavr source files: GPL-3.0-or-later) |
| Espressif QEMU and the local patches | GPL-2.0 |
| AVRDUDE, esptool | GPL-2.0-or-later |
| Arduino AVR core, Arduino-ESP32 | LGPL-2.1-or-later |
| AVR, Xtensa and RISC-V GCC | GPL with runtime exceptions |
| eframe, egui, serde, rustls, flate2 | MIT, Apache-2.0 or ISC |
| ring | Apache-2.0 and ISC |
| Bundled egui fonts | OFL-1.1 and Ubuntu Font License |
| [Assistant icons](../rust-ui/assets/providers/LICENSE) | MIT. The logos remain trademarks |
| PyGObject, libportal, ALSA utils | LGPL and GPL. Host packages, not bundled |

Shipping any binary also needs corresponding source, build instructions and
notices.
