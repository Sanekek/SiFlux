# Checks and tests

Contents: [During iteration](#during-iteration) · [Full workspace](#full-workspace) · [Area checks](#area-checks)

## During iteration

Run quiet, targeted checks for the package or test you are changing:

```sh
cargo test -q -p <pkg> --offline -- <filter>
cargo check -q -p <pkg> --all-targets --offline --message-format=short
cargo clippy -q -p <pkg> --all-targets --offline --message-format=short -- -D warnings
```

`--message-format=short` prints one line per error or warning. Drop it when you
need full rustc spans.

| Package | Path |
| --- | --- |
| `embedded-lab` | `src/` (engine and CLI) |
| `siflux` | `rust-ui/` (desktop app) |
| `siflux-avr` | `avr/` (AVR simulator) |
| `siflux-wires` | `wires/` (wire routing) |

`cargo test -q` already forwards `-q` to the test binary. Do not pass `-- -q`,
because the test harness rejects duplicate quiet flags.

## Full workspace

Before finishing, run the full workspace checks quietly:

```sh
cargo fmt --all
cargo clippy -q --workspace --all-targets --offline -- -D warnings
cargo test -q --workspace --offline
```

## Area checks

Run the matching extra check when you touch one of these areas:

| After changing | Also run |
| --- | --- |
| Builds, simulators, scoring | `python3 tests/simulator.py avr` (1 min), `esp8266` (1 min) or `esp32` (25 min, less in parts). They take a name filter, for example `avr boards::nano_old` for one board |
| Code helper | `python3 tests/simulator.py code` (1 min, needs the ESP32 and ESP8266 tools and the code helper) |
| `avr/` | `python3 tests/avr.py` (30 s, needs the [simavr source](avr.md#how-it-is-checked), takes a name filter) |
| `wires/` | `cargo test -q -p siflux routing_report -- --ignored --nocapture` before and after (10 s). It scores the wires of 36 circuits and draws them if you [give it a folder](design.md#wires) |
| Tidying up (`canvas/neat.rs`) | `cargo test -q --release -p siflux tidy_report -- --ignored --nocapture` before and after (10 s). It compares 36 circuits, see [design](design.md#places-of-parts) |
| Guidance for assistants | [`placement_circuits`](assistant.md#placing-parts) before and after. It uses an account, so ask first |
| Repair sessions or the CLI | `cargo build -q --release --workspace`, then `python3 tests/repair.py` and `tests/wiring.py` |
| Compiler setup | `SIFLUX_TOOLS=/new/folder cargo test -q -p siflux installs_from_arduino -- --ignored` (downloads 75 MB), then the same with `installs_the_code_helper` (118 MB), `installs_for_esp8266` (114 MB) and, on Linux, `installs_for_esp32` (1.4 GB). `SIFLUX_ARCHIVES=/folder` takes the files from there |
| Added boards | `SIFLUX_TOOLS=/folder/with/compiler cargo test -q -p siflux adds_boards_from_the_web -- --ignored` (2 min, downloads 110 MB). `SIFLUX_LINK` and `SIFLUX_BOARD` try others |
| API keys (`assistant/keys/`) | `python3 tests/key_store.py` (Linux, needs GNOME Keyring). It uses a private keyring, never yours |
| ESP32 simulator installer | `python3 tests/esp32_installer.py` |
| `Cargo.lock` | `cargo fetch --locked`, then `python3 tools/licenses.py`. It updates the license texts |
| Docs | `python3 tools/check_docs.py`. Checks links, heading anchors, code fences, `AGENTS.md` budget, `Contents:` on large guides, the 1,200-line `.rs` limit and the 150-line inline/bare test limit. A test compares [`boards.md`](boards.md) with the profiles |

`simulator.py` runs real compilers and simulators on a disposable copy of the
installed tools, so it is always safe. `--part 1/3` runs a third of the tests; CI
shares them between machines that way. Other ignored tests name what they need:
`host` (a local program), `network`, `benchmark` or `account` (ask first).
