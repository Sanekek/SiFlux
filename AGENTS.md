# SiFlux

Embedded IDE: a Rust desktop (`rust-ui/`, binary `siflux`) on a Rust engine
(repository root, crate `embedded-lab`). One Cargo workspace. Linux x86-64 runs
everything. Windows and macOS lack a few features, see
[roadmap](docs/roadmap.md#systems).

## Map

| Path | Package | Contents and guide |
| --- | --- | --- |
| `src/` | `embedded-lab` | `boards` ([boards](docs/boards.md)), `design`, `live` ([simulation](docs/simulation.md)), `desktop` (`ports`: [hardware](docs/hardware.md)), `language`, `library`, `process`, `platform` |
| `avr/` | `siflux-avr` | Dependency-free AVR simulator ([avr](docs/avr.md)) |
| `wires/` | `siflux-wires` | Dependency-free schematic wire router ([design](docs/design.md#wires)) |
| `rust-ui/src/` | `siflux` | `app`, `shell`, `editor`, `canvas` ([design](docs/design.md)), `run`, `project`, `libraries`, `more_boards`, `debugger`, `assistant` ([assistant](docs/assistant.md)), `markdown`, `device` ([hardware](docs/hardware.md)), `setup` ([setup](docs/setup.md)), `update` ([updates](docs/desktop.md#updates)), `licenses`, `tests` |
| `tools/` | — | Pinned downloads, ESP32 simulator installer, QEMU additions, license texts |
| `tests/` | — | Rust and Python tests |
| `fixtures/` | — | Sample sketches and circuits |
| `docs/` | — | One guide per area: [architecture](docs/architecture.md), [decisions](docs/decisions.md), [desktop](docs/desktop.md), [roadmap](docs/roadmap.md), [safety](docs/safety.md), [testing](docs/testing.md) |

If `AGENTS.local.md` exists in the main checkout (the first path in
`git worktree list`), read it before you start. It holds personal preferences
for planning, committing, pull requests and reporting. It never overrides the
checks or [safety rules](docs/safety.md).

## Working here

- Finish the job: change the code, tests and matching doc together, run the
  checks, then report what ran and what did not.
- Refactor, rename and delete freely. Git keeps the history. Do not leave
  compatibility layers, unused code or notes about how things used to be.
- Commit, push or publish only when asked, here or in `AGENTS.local.md`.
- Ask before using a physical device, sending prompts through someone's account
  or changing anything outside the repository. Nothing else needs approval.
- Before adding a crate, check its license and that it builds on Rust 1.89. For
  crates inside the program, `tools/licenses.py` refuses licenses it does not know.
- Fix a failing check or say it fails. Never weaken it to get a pass.
- For files over ~400 lines, search first to locate relevant lines and read
  slices rather than whole files.
- `.ignore` excludes licenses, `Cargo.lock`, `docs/bench-log.md`, ELF binaries,
  testdata and provider assets from default search. Read them
  by path when needed.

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

During iteration, run quiet targeted checks (packages: `embedded-lab`, `siflux`,
`siflux-avr`, `siflux-wires`):

```sh
cargo test -q -p <pkg> --offline -- <filter>
cargo clippy -q -p <pkg> --all-targets --offline --message-format=short -- -D warnings
```

`cargo test -q` already forwards `-q` to the test binary; do not pass `-- -q`.
`--message-format=short` prints one line per error/warning (drop it for full
spans).

Before finishing, run the full workspace checks:

```sh
cargo fmt --all
cargo clippy -q --workspace --all-targets --offline -- -D warnings
cargo test -q --workspace --offline
```

After changing builds, simulators, code helper, `avr/`, `wires/`,
`canvas/neat.rs`, assistant placement guidance, compiler setup,
added boards, API keys, ESP32 installer, `Cargo.lock` or docs, also run the
matching check in [docs/testing.md](docs/testing.md) (docs:
`python3 tools/check_docs.py`).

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
- Keep `.rs` files at 1,200 lines or fewer (split growing modules into
  submodules) and move unit test blocks of 150+ lines to `<module>/tests.rs`.
  Put long domain notes in `docs/` (with `Contents:` on 180+ line guides)
  instead of `AGENTS.md`. `tools/check_docs.py` enforces these budgets. Keep
  generated/binary/fixture noise out of search via `.ignore`.
- UI changes follow [design](docs/design.md) and `rust-ui/src/theme.rs`.
- Release packaging (`release.yml`, `package_release.py`) and `rust-ui/src/update.rs` share `SIFLUX_BUILD_*` env vars, `SHA256SUMS.txt` verification, and exact asset names; keep them in sync ([updates](docs/desktop.md#updates)).

## Safety

These protect users and their hardware. Read [docs/safety.md](docs/safety.md)
before changing project trust, builds, sandboxing, uploads, serial ports,
assistants, MCP, exports, secrets or electrical claims.

- Untrusted or externally changed projects need trust before building; use
  argument arrays, private staging, process groups, Landlock on Linux and no
  shell, outside files or network listeners.
- Assistants and MCP clients edit only the open project, visibly and undoably,
  never saved; builds/runs are visible and stoppable; never read credentials.
- Never open, reset or flash a port without desktop approval (one-time unless
  allowed, stop on doubt/disconnect, never retry except one 5 s built-in USB
  restart); assistant uploads require explicit off-by-default permission and
  clean build/sim/circuit.
- Hide secrets and host paths in results, exports and SiFlux messages; hide
  passwords and keys sent to assistants unless turned off, without blocking.
- Never claim electrical behavior from logs, exit codes, uploads or simulation.
