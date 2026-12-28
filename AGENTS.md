# SiFlux

Embedded IDE: a Rust desktop (`rust-ui/`, binary `siflux`) on a Rust engine
(repository root, binary `embedded-lab`). One Cargo workspace. Linux x86-64 runs
everything. Windows and macOS lack a few features, see
[roadmap](docs/roadmap.md#systems).

## Map

| Path | Contents |
| --- | --- |
| `src/` | Engine: `boards` (profiles and their families), `scoring` and `circuit` (verdicts), `design` (wiring), `live` (simulators, AVR debugger), `desktop` (API for the UI, `ports` for devices), `exercise` (repair sessions), `language` (code helper: clangd client), `library`, `process`, `platform` (files, locks, processes and build tools per system), `cli` |
| `avr/` | AVR simulator, a library without dependencies. See [avr](docs/avr.md) before changing it |
| `wires/` | Finds the ways of the wires in the wiring view, a library without dependencies |
| `rust-ui/src/` | Desktop: `app`, `shell` (layout), `editor`, `canvas`, `run`, `project`, `libraries`, `more_boards`, `debugger`, `assistant`, `markdown` (assistant replies), `device`, `setup`, `licenses`, `tests` |
| `tools/` | Pinned downloads, the ESP32 simulator installer, QEMU additions and the license texts |
| `tests/` | Rust and Python tests, `recorded/` simulator traces |
| `fixtures/` | Sample sketches and circuits |
| `docs/` | One guide per area. Read only the one you need |

If `AGENTS.local.md` exists in the main checkout (the first path in
`git worktree list`), read it before you start. It holds the preferences of the
person you work for and decides how to plan, commit, open pull requests and
report. It never overrides the checks or the safety rules below.

## Working here

- Finish the job: change the code, tests and matching doc together, run the
  checks, then report what ran and what did not.
- Refactor, rename and delete freely. Git keeps the history. Do not leave
  compatibility layers, unused code or notes about how things used to be.
- Commit, push or publish only when asked, here or in `AGENTS.local.md`.
- Ask before using a physical device, sending prompts through someone's account
  or changing anything outside the repository. Nothing else needs approval.
- Before adding a crate, check its license and that it builds on Rust 1.89. For
  crates inside the program, `tools/licenses.py` refuses licenses that it does not know.
- Fix a failing check or say it fails. Never weaken it to get a pass.

## Branches and pull requests

- One topic per branch and pull request. Start from the latest `origin/master`.
  Do not reuse a merged branch or combine separate features in one.
- Report unrelated problems you find. Do not fix them in the same pull request.
- Other people and agents work at the same time. Stay in your own checkout and
  leave branches, worktrees and uncommitted changes that are not yours alone.
- Pull requests are squashed into one commit, named after the title. Write it as
  `feat(rust-ui): add a serial plotter`. Types: `feat`, `fix`, `docs`, `ci`,
  `refactor`, `test`.
- Merge only when CI passes. GitHub then deletes the branch.

## Checks

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --workspace --offline
```

| After changing | Also run |
| --- | --- |
| Builds, simulators, scoring | `python3 tests/simulator.py avr` (1 min), `esp8266` (1 min) or `esp32` (25 min, less in parts). They take a name filter, for example `avr boards::nano_old` for one board |
| Code helper | `python3 tests/simulator.py code` (1 min, needs the ESP32 and ESP8266 tools and the code helper) |
| `avr/` | `python3 tests/avr.py` (30 s, needs the [simavr source](docs/avr.md#how-it-is-checked), takes a name filter) |
| `wires/` | `cargo test -p siflux routing_report -- --ignored --nocapture` before and after (10 s). It scores the wires of 36 circuits and draws them if you [give it a folder](docs/design.md#wires) |
| Tidying up (`canvas/neat.rs`) | `cargo test --release -p siflux tidy_report -- --ignored --nocapture` before and after (10 s). It compares 36 circuits, see [design](docs/design.md#places-of-parts) |
| Guidance for assistants | [`placement_circuits`](docs/assistant.md#placing-parts) before and after. It uses an account, so ask first |
| Repair sessions or the CLI | `cargo build --release --workspace`, then `python3 tests/repair.py` and `tests/wiring.py` |
| Compiler setup | `SIFLUX_TOOLS=/new/folder cargo test -p siflux installs_from_arduino -- --ignored` (downloads 75 MB), then the same with `installs_the_code_helper` (118 MB), `installs_for_esp8266` (114 MB) and, on Linux, `installs_for_esp32` (1.4 GB). `SIFLUX_ARCHIVES=/folder` takes the files from there |
| Added boards | `SIFLUX_TOOLS=/folder/with/compiler cargo test -p siflux adds_boards_from_the_web -- --ignored` (2 min, downloads 110 MB). `SIFLUX_LINK` and `SIFLUX_BOARD` try others |
| API keys (`assistant/keys/`) | `python3 tests/key_store.py` (Linux, needs GNOME Keyring). It uses a private keyring, never yours |
| ESP32 simulator installer | `python3 tests/esp32_installer.py` |
| `Cargo.lock` | `cargo fetch --locked`, then `python3 tools/licenses.py`. It updates the license texts |
| Docs | `python3 tools/check_docs.py`. A test compares `docs/boards.md` with the profiles |

`simulator.py` runs real compilers and simulators on a disposable copy of the
installed tools, so it is always safe. `--part 1/3` runs a third of the tests; CI
shares them between machines that way. Other ignored tests name what they need:
`host` (a local program), `network`, `benchmark` or `account` (ask first).

## Code

- File, lock and process code that differs between systems belongs in
  `src/platform/`. A feature a system lacks gets an `unavailable.rs` beside it
  that says so through `platform::linux_only`. CI covers all three systems.
- stdout carries results or MCP messages only. Diagnostics go to stderr.
- Keep blocking work off the UI thread. No idle polling.
- Bound untrusted input: requests, provider and tool output, logs, runtime.
  Do not cap the user's own content; ask once if it looks unusual.
- Validate in the engine, not in the UI. Errors say what to do next.
- Test failures too, including spaces, Unicode, CRLF and permission errors.
- UI changes follow [design](docs/design.md) and `rust-ui/src/theme.rs`.

## Safety the product guarantees

These protect users and their hardware. Keep them.

- Opening a project only parses data. Projects opened from elsewhere, changed by
  other programs, or containing libraries with suspicious include paths need the
  user's trust before building.
- Reject path traversal, links that escape and swapped paths. Use argument
  arrays, private staging and process groups that die with the parent.
- Assistants and MCP clients can edit only the open project. The user sees every
  edit and can undo it, and nothing is saved.
- Projects created in SiFlux and projects the user has trusted can be built and
  simulated by the user and their assistant. Edits made inside SiFlux, libraries
  added in SiFlux (unless include-path warnings fire) and switching boards keep
  that trust. Opening an untrusted project or changes from other programs ask again.
- The user can let external apps build what was made in SiFlux since it started without
  that question. This is off by default. A project that was opened, changed by another
  program, or has unreviewed library include warnings still needs the user's trust.
- They see the results: compiler messages, serial output and circuit values.
  Passwords, keys and host paths are hidden first.
- The user sees each build and run, and can stop it at any time. The chat stops by
  itself when the assistant gets the same result again and again. The user can also
  set a limit on tries.
- On Linux, these builds can read only the project, its libraries and the tools. Where
  a system can't limit that, the trust window says so.
- They get no shell, files outside the project or network listeners.
- Provider sign-in stays in the official clients. Never read credentials.
- Never open, reset or flash a port without approval from the person at the desktop.
  An approval counts once, unless they allow more. On doubt or disconnect stop. Never
  retry. One exception: an upload approval for a board with built-in USB covers its
  restart. The upload may go on once, only with the expected device on the same USB port
  within 5 seconds.
- They can allow an assistant to upload the open project to one board. The assistant in
  the chat and each connection of an external app need their own permission. This is off
  by default, and only they can turn it on. It ends when the board disconnects or looks
  different, an upload fails, the app disconnects, another project or board type is
  chosen, or SiFlux closes.
- They can also let every external app upload without a question. This is off by default too,
  and stays on until they turn it off. It covers only the board that they chose in the
  toolbar. SiFlux asks again after an upload failed or was stopped, and if it could not
  check every state of the circuit.
- The assistant can then upload only what was just built from the project. If the board
  has a simulator, the program must have run there without an error. The circuit check
  must show no exceeded limit.
- After an upload it can read what the board prints. Other assistants don't get that. It
  never sends anything to the board, picks a port or erases the chip.
- The user sees each upload and can turn this off at any time.
- Keep secrets and host paths out of exports and of all messages that SiFlux writes.
  Hide passwords and keys in what users send to assistants, unless they turned that
  off, but block nothing.
- Never claim electrical behavior from logs, exit codes, uploads or simulation.
