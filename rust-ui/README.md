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

On Linux Wayland the preview requests nonblocking buffer swaps to keep
the UI responsive when a workspace stops receiving frame callbacks.
The driver can override this request. X11 retains the default swap interval.
To check on Hyprland, leave an editor open, switch to another workspace
for 30 seconds, then return and type. Repeat with a blinking caret and
check for a compositor timeout. Three private headless Sway workspace
cycles acknowledged hidden window configuration events with software
rendering. Hyprland with NVIDIA remains unverified.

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
  **Project → Add wiring to sketch** keeps existing files and selects the
  Uno. **Tools → RGB example** or Ctrl+Shift+N opens the populated demo.
  Follow the [circuit editing walkthrough](../M4.md#create-a-custom-circuit).
  Drag parts from the library, double-click or use Enter to place them.
  R rotates during placement or movement. Esc cancels. Select with a
  rectangle, Ctrl or Shift. Use Ctrl+C, Ctrl+X and Ctrl+V within the
  circuit, Delete to remove and Ctrl+Z to undo. Middle-drag or hold Space
  and left-drag to pan. Scroll to zoom around the pointer.
- Double-click a name or value on the canvas, or use **Properties** to
  apply a preset, color or value to same-kind selections. Type `4.7k` or
  `4700` for 4.7 kΩ. Enter applies and Esc cancels. Click two pins to
  toggle a wire. Right-click a pin to disconnect it. Dots mark shared
  branches. Only explicit pin pairs connect. The bounded router yields
  between wires on large drawings. Some wires may be absent while
  **Routing…** is visible. Crowded plans can still have overlaps.
- During approved interactive simulation, hold a pushbutton, Shift-click
  to latch or release it, or click a switch. Pause and Resume keep the
  same run. Restart requests fresh approval. Stop ends the run.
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
- **Edit → Review edits** accepts offline project replies
  for review, rejection, acceptance and undo. For example, try this in a
  new sketch. The summary and both source versions appear before applying.

```json
{"summary":"Add a comment","files":[{"name":"Untitled.ino","text":"// Example\nvoid setup() {}\nvoid loop() {}\n"}],"parts":[],"remove":[],"disconnect":[],"connect":[],"action":"none","contact":0}
```

## Codex panel

On Linux x86-64 install the official Codex CLI separately using the
`openai-codex` package. Sign in outside SiFlux with `/usr/bin/codex login`.
Check `/usr/bin/codex login status` in a terminal. The panel uses the static
executable at `/usr/lib/openai-codex/bin/codex` and requires Linux Landlock.
Version 0.177.4 is the minimum. Newer version numbers have no upper limit.
The client must still support the restricted execution options and structured
output. A failed request never retries with weaker restrictions.

- Choose a model and reasoning level below the composer. The fixed choices
  come from the installed 0.177.4 catalog. Availability depends on your
  account. Leave both at default to use the installed client's defaults.
- **Agent** sends the board, all current files including unsaved text and
  read-only project instructions, wiring if present and completed chat turns
  to the default Codex account. Hover over the scope line to see filenames.
  Inspect files before sending. The local filter catches only some secrets
  and host paths. **Chat only** excludes project data and disallows changes
  and runs. Switching modes, changing projects or **New chat** resets the
  conversation and Turbo. History is in memory only.
- Enter or **Send** submits a message. Shift+Enter adds a line. Try
  “Make the built-in LED blink at 2 Hz.” **Stop** cancels the active request.
  Firmware edits apply to existing tabs in memory. Expand **Changes** to
  inspect them. **Undo changes** restores the previous snapshot while
  the project still matches. Save explicitly. Combined wiring changes
  have inline Apply and Reject controls.
- **Turbo** skips wiring review. For an approved run with a recognized
  compiler error it sends one repair request with the same project, chat
  and first recognized filename and line number. Compiler logs stay local.
  Each build or simulation requires explicit trust in the displayed snapshot,
  tools and dependencies. Review all generated code. There is no sandbox
  for untrusted builds. Agents cannot delete files, install libraries,
  invoke a shell or access physical boards.
- One request at a time, 32 messages, 1 MiB prompt, 256 KiB reply, 5 seconds
  for the version and 120 seconds for the reply. Start a new chat on overflow.
  CLI requests use private temporary directories, restricted execution and
  ephemeral sessions. Landlock limits executable launches only. Use a trusted
  client and host. Provider retention policies still apply.

The [CLI review](../M3.md#codex-sidebar) covers provenance, licensing and
runtime dependencies. No client binary is bundled. Rechecked the official
[non-interactive interface](https://developers.openai.com/codex/noninteractive/),
[authentication](https://developers.openai.com/codex/auth/) and
[provider policies](../M2.md#provider-policy) on 2026-12-15. Use an eligible
account and follow workspace policies. SiFlux never handles sign-in tokens.

## Scope and checks

M2b, M3 and M4 stay open. Use the [Qt frontend](../M3.md#launch) for
quota refresh, saved chat sessions,
setup dialogs, native file selection, saved pane preferences, graphical
proposal comparison and the full serial load test. The Rust version
still differs in multi-file operations, keyboard navigation, session
handling and accessibility. The Qt sources and C ABI remain for that build. The Rust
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

On Linux x86-64 the three commands above passed with 33 offline frontend
tests. Python 3 is required for the process group fixture. Scripted replies
and headless UI input covered model and effort selection, keyboard and
button sending, cancellation, stale edits, Turbo, diagnostic filtering and
expired build approval. Version parser fixtures include newer minor and
major versions. The optional restricted launch passed with the local
0.177.4 package using only version and help output. Run it from `rust-ui`
with `cargo test --locked --offline restricted_client_help -- --ignored`.
Signed-in replies and actual newer binaries remain unverified.

The tests also cover both recorded verdicts, file bounds, CRLF, Unicode,
permissions, links, recovery, conflicts, rename and undo, invalid wires,
proposal scope, board and contact validation, input-bound approvals and
headless egui pointer and keyboard events. Circuit tests cover all 14
library parts, the 17 reference routes and five branch points, value
conversion, group edits, clipboard, drag cancellation, atomic undo,
invalid edits at save time and simulated contact commands. Native
release checks used a private Wayland compositor and virtual input
for the [populated schematic comparison](COMPARISON.md#populated-circuit-check).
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
