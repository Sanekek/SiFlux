# SiFlux · Embedded Lab

**[Rust desktop · Linux](rust-ui/README.md)** is the sole desktop frontend and the authoritative desktop application. It uses the shared Rust engine directly in the repository root. Run `cargo run --manifest-path rust-ui/Cargo.toml --release --locked --offline` after caching dependencies. [Historical transition measurements](rust-ui/COMPARISON.md) record the earlier comparison with the removed Qt prototype as provenance only. Qt is unsupported: no frontend, dependency, fallback or development target remains.

**[M4 · Circuit workspace](M4.md)** supports custom wiring plans. Choose **File → New circuit** for the selected AVR or ESP profile. Drag parts onto the schematic, edit values in **Properties** or by double-clicking a canvas label, and click pairs of pins to wire them. Press **F5** to [simulate buttons, switches and LEDs on all 19 AVR profiles](M4.md#avr-wiring-and-gpio) or use [experimental ESP wiring on nine profiles](M4.md#esp-wiring-and-gpio) on Linux x86-64. Custom plans support firmware builds plus static checks for supply conflicts, shorts and polarity. The **Tools** menu includes bundled GPIO examples for LED output, active-low and active-high buttons, switches and two-button control across Uno, Mega, Leonardo and ESP32. The fixed button and LED kit remains a simulation fixture for tests, the CLI and local agent tools; the desktop does not create it. You can edit firmware with **Show code**.

**[M2b · Assistant panel](M3.md#assistant-panel)** is available on Linux through a separately installed [Codex, Claude Code, Antigravity or OpenCode CLI](rust-ui/README.md#command-line-agents), a [local Ollama or LM Studio server](rust-ui/README.md#local-model-servers), or an [Anthropic, OpenAI, Gemini or OpenRouter API key](rust-ui/README.md#api-key-services). With the opt-in [MCP bridge](rust-ui/README.md#mcp-bridge), Claude Desktop, Cursor and other MCP clients can read the open project after approval and send changes for review in SiFlux. The Rust desktop's **Agent** mode sends the board, current files, [project instructions](M3.md#project-instructions), wiring when present and completed chat turns. It can propose firmware replacements and [wiring changes](rust-ui/README.md#review-wiring) for review, and offers separately approved builds and checks. **Chat only** excludes project data and disallows edits and runs. New projects include an editable read-only `AGENTS.md`. The panel remembers model and reasoning choices in its preferences. Saved chat sessions, a manual attachment picker and some multi-file operations from the removed Qt prototype remain open gaps in Rust; M2b stays open.

Choose the backend from the menu on the [panel](M3.md#assistant-panel) title and hide the panel with its name at bottom right. **+ New chat** clears the in-memory conversation; chat history is not saved to disk. SiFlux bundles no client and never handles client sign-in. All editing and simulation also work manually without an assistant.

**[M3 · Native desktop](M3.md)** is the Rust desktop. It can create, edit and recover multi-file sketches, compile trusted sketches for [19 AVR profiles](M3.md#avr-build-targets) and [nine ESP32 boards](M3.md#esp32-build-targets), navigate diagnostics, measure D13, replay UART and [show live simulated serial output](M4.md#live-serial-monitor). Linux x86-64 headless tests and private display checks cover current work; native display and resource qualification remain open. Agent uploads and physical serial access stay disabled; operator-approved Linux uploads and physical serial monitoring are described in [M5a](ROADMAP.md#m5a--early-physical-uno-and-esp32).

With cached Cargo dependencies on Linux x86-64, build and run the Rust desktop from the repository root.

```sh
cargo build --manifest-path rust-ui/Cargo.toml --release --locked --offline
./rust-ui/target/release/siflux
```

Editing and wiring work immediately. ESP32 compilation needs the [separate offline add-on](M3.md#offline-esp32-setup). On Linux x86-64, click **Build** or **Run** with no Uno tools configured, or choose **Tools → Set up Uno tools…**. Review the destination and click **Install tools**. After setup, click **Build** or **Run** again and review the sketch trust prompt. No restart is needed.

Setup reuses verified local inputs and downloads missing or mismatched ones from Arduino and GitHub only after approval (about 78 MB for all files). It requires system Python 3.12+, a C compiler and util-linux with [namespace support](#reproduce-offline). See [desktop setup](M3.md#uno-tool-setup) for details. For [offline desktop setup](rust-ui/README.md#offline-simulator-setup-linux-x86-64), choose **Local files**. For offline CLI installation, supply the [pinned inputs](#reproduce-offline), run `python3 tools/provision.py` and launch SiFlux.

After upgrading, set `SIFLUX_HOME` to your existing sketchbook and `M1A_HOME` to your existing Uno installation to keep using them. The new defaults do not migrate data automatically.

The desktop finds `${XDG_DATA_HOME:-$HOME/.local/share}/SiFlux/Uno` on future launches. An explicit `M1A_HOME` takes priority. The CLI and live tests still require that variable. Old tool directories without the button worker support Blink only. Use **Tools → Simulator setup → Update simulator** to add the AVR wiring worker. See [M3 controls](M3.md) and [M4 checks](M4.md#checks).

**[M2 · Repair an Uno sketch](M2.md)** runs on Linux x86-64. A manual CLI and local MCP stdio tools share the same restricted exercise. Change the high and low delays, compile and measure D13 in simavr. No provider account, API key, background service, GUI or physical device required.

**[M1b qualification](M1B.md) remains open.** All four fixtures have Linux results. Windows x86-64 and Apple Silicon macOS still need native runs. Their M2 commands are disabled.

## Start without Arduino or simavr

With a cached Rust toolchain and locked sources, replay a saved trace from the repository root. The second replay deliberately exits 1.

```sh
cargo build --release --locked --offline
target/release/embedded-lab replay < evidence/m1b/linux-x86_64/2hz/trace.json
target/release/embedded-lab replay < evidence/m1b/linux-x86_64/1hz/trace.json
```

## Historical M1a baseline

**M1a passed on Linux x86-64, 2026-12-12.** Arduino CLI compiled two Uno sketches offline. Upstream simavr 1.7 ran both images from reset for 64 million cycles each. The 2 Hz image passed. The 1 Hz image failed even though its emulated USART sent `PASS 2 Hz\r\n`. The CLI scores the simulated D13 direction and level independently of UART.

| Sketch | Raw D13 evidence | Complete periods | Period | Duty | Verdict | Compile / emulate |
| --- | --- | ---: | ---: | ---: | --- | --- |
| [2 Hz](fixtures/2hz.ino) | [trace](evidence/m1a/simavr/2hz/trace.json) · [manifest](evidence/m1a/simavr/2hz/manifest.json) | 6 | 500.000375 ms | 49.999988% | [pass](evidence/m1a/simavr/2hz/summary.json) · exit 0 | 383 / 403 ms |
| [1 Hz](fixtures/1hz.ino) | [trace](evidence/m1a/simavr/1hz/trace.json) · [manifest](evidence/m1a/simavr/1hz/manifest.json) | 2 | 1000.000375 ms | 49.999994% | [period failure](evidence/m1a/simavr/1hz/summary.json) · exit 1 | 393 / 393 ms |

These are single release runs on Omarchy 4.6.1, Linux 7.3.6-17-omarchy, x86-64, glibc 2.44. Wall times exclude provisioning and evidence export. The release CLI occupied 909,728 bytes, the native observer 919,472 bytes and the private tool installation about 294 MiB.

## Run the demo

After [offline setup](#reproduce-offline), run one command at a time with `M1A_HOME` set. Only the first should return zero. The other three intentionally return 1.

```sh
./target/release/embedded-lab 2hz
./target/release/embedded-lab 1hz
./target/release/embedded-lab stuck-high
./target/release/embedded-lab pullup
```

## Reproduce offline

Use a trusted checkout and tool cache. Linux setup needs Rust stable with Cargo, rustfmt and Clippy (declared minimum 1.89, tested 1.99.1), host C compiler (GCC 16.2.1), Bash, Python 3.12+ (tested 3.14.10) for setup, and util-linux `/usr/bin/unshare` (2.42.4) with unprivileged user, network and PID namespaces. Verify the namespace prerequisite with `unshare -Urnpf --kill-child=KILL /usr/bin/true`. No sudo or system installation.

1. Use the exact Arduino CLI 1.6.0 Linux binary (commit `50a0e80da`) from the installed Arduino IDE at `/opt/arduino-ide/resources/app/lib/backend/resources/arduino-cli`, or set `ARDUINO_CLI` to an identical binary.
2. Place the seven `common` and `linux` archives listed in [tools/archives.json](tools/archives.json) in `~/.arduino15/staging/packages` or set `ARDUINO_ARCHIVES` to their directory. The filenames and SHA-256 pins match the local [Arduino package index](https://downloads.arduino.cc/packages/package_index.json). Setup copies and verifies the CLI and archives before extraction. It creates an independent data directory with empty package and library indexes. Missing inputs stop setup. No fallback to the user's sketchbook or IDE settings.
3. The locked Cargo sources must be cached. For an explicitly networked setup only, populate a fresh cache with `cargo fetch --locked --target x86_64-unknown-linux-gnu`. The recorded run used an existing local cache.
4. Supply the [simavr v1.7 source archive](https://github.com/buserror/simavr/archive/refs/tags/v1.7.tar.gz) as `/tmp/simavr-1.7.tar.gz` or set `SIMAVR_ARCHIVE` to its path. Provisioning verifies SHA-256 before extraction and builds the Uno observers from selected upstream sources offline. For an existing installation from the temporary interpreter experiment, use a fresh directory.

From the repository root in Bash, run the software-only checks and build the CLI.

```sh
set -eu
export CARGO_NET_OFFLINE=true
cargo fmt --all -- --check
# Evidence hashes pin the two scorers to their original formatting.
rustfmt --edition 2024 --check --config "max_width=100,use_small_heuristics=Default" src/lib.rs src/circuit.rs
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 tools/check_docs.py
python3 tests/integrity.py
cargo build --release --locked
```

Then provision once into a fresh private directory on an executable filesystem and run both cases. The parent must be trusted. Keep `M1A_HOME` set in the same shell. A persistent private cache location also works.

```sh
export M1A_HOME="$(mktemp -d)/M1a µ"
python3 tools/provision.py
target/release/embedded-lab 2hz
status=0
target/release/embedded-lab 1hz || status=$?
test "$status" -eq 1
printf 'PASS 2 Hz\r\n' | cmp - "$M1A_HOME"/runs/1hz-*/uart.bin
cat "$M1A_HOME"/runs/*/trace.json
for image in "$M1A_HOME"/runs/*/flash.bin; do
  "$M1A_HOME"/data/packages/arduino/tools/avr-gcc/*/bin/avr-objdump -D -b binary -m avr5 "$image"
done
# Explicit Linux failure, supervisor and comparison tests. These add four runs.
cargo test --workspace --locked -- --ignored --test-threads=1
```

The glob for the UART comparison assumes one fresh pair. Later use the run ID from stdout under `$M1A_HOME/runs/`. Each summary fits one line of at most 4 KiB. Exit 2 means inconclusive and 3 means execution error. Diagnostics use stderr. The authoritative run includes the HEX, loaded bytes, raw transition trace, separate UART bytes and manifest. Exports under [evidence/m1a/simavr](evidence/m1a/simavr) omit firmware binaries. SHA-256 values bind inputs and evidence for comparison. They provide no protection against someone who can rewrite the evaluator or its directory.

## What was checked

- M1a used two trusted sources. Blink runs select one of four embedded fixtures by ID. The [button fixture](M4.md) has a separate observer and check. [Approved M2 sessions](M2.md) can edit two delay literals in the 1 Hz template. Replay reads trace data on stdin. Each build stages one sketch in a new directory. Arduino CLI uses `arduino:avr:uno`, a clean build, two jobs and [update notifications disabled](https://docs.arduino.cc/arduino-cli/configuration/). The pinned core's `boards.txt` selects ATmega328P at 16 MHz with the standard variant. Its [pin table](https://github.com/arduino/ArduinoCore-avr/blob/master/variants/standard/pins_arduino.h) and locally checked header map D13 to PB5.
- AVR objcopy converts the application-only HEX starting at byte zero. The 176- and 252-byte images include reset vectors and startup code. Both sketches supply their own main and use avr-libc delays. The [native observer](tools/observe.c) checks the loaded bytes in simavr flash, samples DDRB5 and PINB5 at reset and after every instruction, and records changes. UART0 output interrupts capture bytes at data register writes. The [scorer](src/lib.rs) receives only the GPIO trace.
- Score [8,000,000, 64,000,000) cycles, retaining the preceding state. Require continuous output and at least five complete rising-to-rising periods. Every period must be 7,920,000–8,080,000 cycles with one fall and 49–51% high, inclusive. A bad period takes priority over too few intervals. Report it at the closing rise, when the interval is measured. A gap, overflow or missing direction prevents a pass.
- Hand calculation for the first complete 2 Hz interval gives 16,000,029 − 8,000,023 = 8,000,006 cycles, high for 12,000,025 − 8,000,023 = 4,000,002. At 1 Hz, 32,183,295 − 16,183,289 = 16,000,006 cycles, high for 24,183,291 − 16,183,289 = 8,000,002. The first violation closes at **2.0114559375 s**. The [separate UART capture](evidence/m1a/simavr/1hz/uart.bin) contains all 11 bytes of the false claim.
- Cross-check against the disassembly and [AVR instruction timing](https://onlinedocs.microchip.com/oxy/GUID-06C36746-0136-4691-8940-69BFD41FCC56-en-US-1/GUID-64F3D141-2594-4755-9103-550108045801.html). The 24-bit counters start at 0x0c34ff and 0x1869ff. Each half-delay costs three loads, 5N − 1 cycles of subtraction and branching, then a two-cycle jump and a NOP, totaling 5N + 5. Two two-cycle port writes and the loop jump add six cycles per period. All eight measured periods match.

## Why the 1 Hz startup moved

The [comparison test](tests/simavr.rs) checks source, HEX and loaded image digests against the preserved [2 Hz](evidence/m1a/2hz/manifest.json) and [1 Hz](evidence/m1a/1hz/manifest.json) baselines from the retired interpreter. Every 2 Hz transition matched exactly. Every 1 Hz transition after reset moved 33,350 cycles (2.084375 ms) later, including the switch to output. All periods and high times matched exactly. The M1b scorer digest is checked against current source separately.

The sketch polls the UART before configuring D13. The earlier model allowed a queued byte and counted 10 bits per 8N1 frame. With 11 bytes the span between first and last writes was 149,770 cycles. In [simavr 1.7's UART code](https://github.com/buserror/simavr/blob/v1.7/simavr/sim/avr_uart.c), the baud calculation always adds a parity bit and polling waits for an empty transmit buffer. At UBRR = 103, each modeled frame takes 11 × 16 × 104 = 18,304 cycles. A diagnostic run observed the UDR stores at PC 0xba from cycle 150 through 183,270 at 18,312-cycle spacing including polling overhead. The span difference is 183,120 − 149,770 = 33,350 cycles. The reported failure uses the original simavr clock. Treat UART timing as model-specific. Physical timing, LED current, external circuits and Arduino Timer0 delays remain unverified.

## Limits and test results

Trusted local use only. Treat the entire provisioned tree, Rust build inputs and host tools as trusted throughout execution. No project-supplied commands or path arguments. The Linux tool launcher clears inherited settings and uses a separate network and PID namespace, private working directory and process group. Those controls do not isolate hostile code or restrict same-user filesystem access. No hardware commands are exposed.

Allow one active run per tool root, up to 64 retained attempts including incomplete ones. Archive results manually before removing old run directories. Ignore any run with an `incomplete` marker or missing manifest. The build and conversion share 120 s, emulation has 30 s, each log stream drains concurrently with 1 MiB retained in memory and excess counted. The observer stops at overflow of 100,000 events. UART capture is limited to 4 KiB. No global disk or RAM quota is enforced.

For M1a, formatting, Clippy, six ordinary Rust tests, the explicit Linux timeout test and the two-image CLI comparison passed. Manual checks included spaces and Unicode, CRLF, missing and non-executable CLI, invalid arguments, concurrent invocation, a corrupt simavr archive and a modified worker. SIGINT and forced parent death stopped active compiler and observer processes. The saved runs' SHA-256 digests were rechecked against the local inputs and outputs.

## Dependencies and licensing

- [Arduino CLI](https://github.com/arduino/arduino-cli/blob/master/LICENSE.txt) and the installed discovery/monitor packages carry GPLv3 terms. The built-ins satisfy CLI setup only. [Arduino ctags](https://github.com/arduino/ctags) 5.8-arduino11 reports GPLv2 upstream. Arduino AVR 1.8.8 core headers carry LGPL-2.1-or-later notices. External AVR GCC 7.3.0-atmel3.6.1-arduino7 and binutils 2.26.20160125 are GPL tools. Review GCC runtime exceptions, avr-libc 2.0.0 BSD-style notices and individual files before distributing firmware.
- [Cargo.lock](Cargo.lock) pins crates.io sources. Serde and serde_json encode evidence, libc provides Linux process controls and ring supplies SHA-256 and random IDs. The first three use MIT or Apache-2.0 terms. Ring includes Apache-2.0 and ISC code and requires a native compiler. Preserve transitive license and attribution notices including Unicode data before shipping. No application license selected. These are private local builds. No third-party tools are bundled for distribution. Recheck advisories and rerun all four fixtures before updating any pin, particularly the older AVR toolchain.
- The worker links selected upstream simavr 1.7 sources locally. Its selected source headers specify GPL-3.0-or-later. The ATmega328P header includes Atmel's three-clause BSD terms. Keep the license texts and notices, provide corresponding source and build instructions, and resolve GPL-compatible distribution terms before shipping. The archive digest matches the [FreeBSD port record](https://www.freshports.org/devel/simavr/?branch=2026Q2). The 2021 release is a pinned experiment. Reassess maintained revisions, UART behaviour and native dependencies before cross-platform adoption. [Upstream license](https://github.com/buserror/simavr/blob/v1.7/COPYING)
