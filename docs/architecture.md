# Architecture

How the workspace crates, desktop event loop, engine boundary and headless UI
tests fit together.

Contents: [Workspace crates](#workspace-crates) · [Desktop loop and workers](#desktop-loop-and-workers) · [Engine boundary](#engine-boundary) · [Headless UI tests](#headless-ui-tests)

## Workspace crates

| Package | Path | Role |
| --- | --- | --- |
| `embedded-lab` | `src/` | Engine library and `embedded-lab` CLI |
| `siflux` | `rust-ui/` | Native desktop app (`eframe`/`egui`) and `siflux mcp` stdio server |
| `siflux-avr` | `avr/` | Dependency-free AVR simulator |
| `siflux-wires` | `wires/` | Dependency-free schematic wire router |

Dependencies flow one way: `siflux` depends on `embedded-lab` and
`siflux-wires`; `embedded-lab` depends on `siflux-avr`. When invoked as
`siflux mcp`, `rust-ui/src/main.rs` calls `assistant::mcp::main` and exits
without opening a window.

## Desktop loop and workers

`App` (`rust-ui/src/app.rs`) holds all UI and project state: `project`, `clean`,
`book`, `panes`, `editor`, `canvas`, `monitor`, `agent`, `bridge`, `debugger`,
`language`, `dialog` and `palette`.

`eframe::App::update` stays non-blocking on the UI thread:

1. Polls worker results (`monitor.poll`, `poll_inline_upload`,
   `poll_quick_serial`, `poll_upload_recovery`, `poll_agent`, `poll_bridge`,
   `poll_libraries`, `poll_catalog`, `hear_helper`).
2. Processes shortcuts, paints `layout(ctx)` (`rust-ui/src/shell.rs`) and
   `dialog(ctx)`, then calls `monitor.answer(ctx)`.
3. Saves debounced recovery drafts (`update_draft`) and notifies clangd
   (`tell_helper`).

Blocking work runs on background threads and reports back via channels or
shared handles:

- **Builds and simulations**: `run::Monitor` (`Worker` + `Arc<Operation>`) in `rust-ui/src/run.rs`
- **Assistant requests and model discovery**: `assistant::Agent` in `rust-ui/src/assistant.rs`
- **MCP socket bridge**: `assistant::bridge::Bridge`
- **Code helper (clangd)**: `app::language::Link`
- **USB ports, serial monitor and uploads**: `device::{ports, serial, upload}`
- **Analog circuit solving**: `canvas::circuit`

## Engine boundary

`src/desktop.rs` is the desktop's facade over the engine: `boards`, `design`
(wiring and analog solver), `live` (AVR/ESP32 simulators, debugger and firmware
builds), `desktop::ports` (USB port discovery, serial monitor, and AVR and ESP32
uploads on Linux, Windows and macOS; ESP8266 uploads on Linux), `scoring` and
`process`.

Validation, project trust checks, build confinement (`src/platform/`) and
hardware approval rules live in the engine. The UI freezes project snapshots
before trusting or building them.

## Headless UI tests

`rust-ui/src/tests.rs` runs real `egui` frames without a display:

- `desktop()` returns `(Fixture, App, Context)` backed by an isolated temp sketchbook.
- `frame(app, ctx, events)`, `click`, `dialog_labels`, `dialog_click`,
  `text_shapes`, `finish_reply` and `circuit_shows` drive input and read rendered text.
- `BOOKS` (`RwLock`) isolates per-test sketchbooks (`Alone` serializes
  global-state tests such as added boards). The `TOOLS` thread-local overrides
  compiler tool directories.
- Topic test suites live in `rust-ui/src/tests/*.rs`.
