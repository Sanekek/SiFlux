# SiFlux desktop in Rust

Linux x86-64 development target. Separate Cargo manifest to isolate the native
window system dependencies and lockfile from the CLI, MCP and Qt builds.
Rust 1.89 or later.

## Dependencies

Use the crates.io release of [eframe 0.33.3](https://docs.rs/eframe/0.33.3/eframe/)
from the [egui project](https://github.com/emilk/egui), the upstream egui
maintainers' native framework. This older release line supports the project
MSRV. Review fixes before distribution. Upstream supports desktop and web.
Enable only bundled fonts, Glow (OpenGL via glutin), Wayland and X11 on Linux.
Requires a working GL driver, EGL or GLX, libxkbcommon and the matching display
client libraries. eframe and egui are MIT or Apache-2.0. Retain license and
copyright notices, bundled font licenses, and applicable Apache notices, and
review transitive licenses and changes before any redistribution. The locked
Linux tree includes OFL-1.1 and Ubuntu-font-1.0 font terms and Unicode-3.0,
ISC, BSD, MIT and Apache notices. Host fonts are read from fixed system paths
and are not bundled by this project. No release
or system library redistribution is approved.

## Run

From the repository root, explicitly prepare the locked packages once on an
online development host. The application itself does not fetch packages.

```sh
cargo fetch --manifest-path rust-ui/Cargo.toml --locked --target x86_64-unknown-linux-gnu
cargo build --manifest-path rust-ui/Cargo.toml --release --locked --offline
./rust-ui/target/release/siflux
```

Use Linux with procfs, a local filesystem supporting renameat2, and a
trusted private sketchbook. The default is `$HOME/SiFlux`. Set
`SIFLUX_HOME` to an absolute folder under an existing trusted parent to
select another book. The app creates the final directory with mode 0700
when missing. Use a separate book for this preview. It takes a directory
lock, which does not coordinate with the Qt lock file. Never run both on
one book. Copy trusted sketch directories into it with matching folder
and main file names such as `Pulse/Pulse.ino`. Keep backups.

- **File** creates, opens and saves projects in this book. **+ File** adds
  headers, C++ sources or project instructions. Ctrl+S saves, Ctrl+Shift+S
  saves a new copy, Ctrl+F searches, F3 repeats, Ctrl+G navigates to a
  line, Ctrl+Z undoes typing and Ctrl+W closes the active editor.
  Drafts are local plaintext. Recovery opens as a copy. If a save is
  interrupted, preserve and inspect the project, `.siflux-stage` and
  `.rust-draft*` before making further changes. Save publishes an entire
  replacement directory. Original inode numbers, modes and file
  metadata are not retained. Shared writers and network filesystems are
  unsupported. Bounded local file operations can still stall on slow disk.
- **File → New circuit** or Ctrl+Alt+N creates a custom Uno design.
  Drag or double-click library parts. Click two pins to toggle a wire,
  right-click to disconnect, use Shift-click for group selection, drag to
  move, scroll to zoom and middle-drag to pan. Use **Properties** for
  names, colors and integer base units. Explicit endpoint pairs define
  connectivity. The simpler orthogonal router can overlap components and
  tracks. **File → RGB example** or Ctrl+Shift+N loads the shared fixture.
- **Tools → Replay** uses committed 1 Hz and 2 Hz observations. Check
  **Pin inspector**, **D13 trace** and **Serial monitor**. Replaying
  captured bytes changes no measurement. GPIO panel levels and LED
  symbols are qualitative. No physical ports, uploads or device I/O.
- For local trusted builds, set `M1A_HOME` before starting the app to a
  separately provisioned [tool root](../M3.md#uno-tool-setup). For example,
  if the previous setup installed the Uno tools at the default location,
  run `M1A_HOME="$HOME/.local/share/SiFlux/Uno" ./rust-ui/target/release/siflux`.
  Ctrl+B builds, F5 requests Uno simulation, Esc cancels, F8 navigates
  to a retained diagnostic. **Project → Sample pins and UART** uses
  host-time observations. Verify the selected board and every file before
  approving each frozen snapshot. No sandbox for untrusted firmware.
  Only firmware enters the build. Project instructions are excluded.
- **Edit → Review edits** and the right pane accept offline project replies
  for review, rejection, acceptance and undo. For example, try this in a
  new sketch. The summary and both source versions appear before applying.

```json
{"summary":"Add a comment","files":[{"name":"Untitled.ino","text":"// Example\nvoid setup() {}\nvoid loop() {}\n"}],"parts":[],"remove":[],"disconnect":[],"connect":[],"action":"none","contact":0}
```

## Scope and checks

M2b, M3 and M4 stay open. The right pane is offline. Its model and quota
indicators are inactive. No prompts, files or credentials are sent.
Use the [Qt frontend](../M3.md#launch) for connected Codex workflows,
setup dialogs, native file selection, saved pane preferences, detailed
schematic editing and the full serial load test. The Rust version does
not yet reproduce all multi-file operations, keyboard shortcuts, canvas
gestures, unit conversion, session handling or the Qt accessibility
behavior. The Qt sources and C ABI remain for that build. The Rust
executable calls the library directly.

```sh
cd rust-ui
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
```

These tests run without hardware, network access, tool provisioning or a
display. See the [Linux comparison](COMPARISON.md) for separate native
window evidence and [M3 checks](../M3.md#checks) for the reference suite.

## Verification record

On Linux x86-64, the three commands above passed with 13 Rust frontend
tests. They cover both recorded verdicts, file bounds, CRLF, Unicode,
permissions, links, recovery, conflicts, rename and undo, invalid wires,
proposal scope, board and contact validation, input-bound approvals and
headless egui pointer and keyboard events. Native smoke checks opened
the release editor and circuit views on a private Wayland compositor.
The Rust UI has no new live compiler, simulator, provider, physical
display or bench qualification from these checks.

From the repository root, the following reference checks passed with
`CARGO_NET_OFFLINE=true`. Both original Qt offscreen scales passed.
The ignored tests requiring real tools were left disabled.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
cargo test --workspace --all-features --locked --offline
cargo build --release --locked
python3 tests/m2.py
python3 tests/m4.py
clang-format --dry-run --Werror desktop/*.cpp desktop/*.h
cmake --build target/m3 -j3
ctest --test-dir target/m3 --output-on-failure --timeout 20
python3 tools/desktop.py --verify
python3 tests/setup_linux.py
python3 tools/check_docs.py
python3 tests/integrity.py
```
