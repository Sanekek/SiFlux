# SiFlux desktop in Rust

`rust-ui/` is the sole desktop frontend and the authoritative desktop
application. The shared engine remains Rust in the repository root. The
former Qt prototype has been removed; Qt is unsupported with no frontend,
dependency, fallback or development target. Linux x86-64 is the current
desktop target. The separate Cargo manifest isolates the native window system
dependencies and lockfile from the CLI and MCP package. Rust 1.89 or later.
See [offline checks](#scope-and-checks) and the [refactor benchmark](PERFORMANCE.md).

## Find the code

| Working on | Start here |
|---|---|
| Editor, shortcuts and recovery | [App state and dialogs](src/main.rs), [panes and menus](src/chrome.rs), [text editing](src/editor.rs) |
| Files and build approval | [Snapshots and replies](src/project.rs), [sketch picker](src/picker.rs), [private sketchbook](src/store.rs), [workers and replay](src/run.rs) |
| Agent changes | [Prompts and review](src/agent.rs), [provider selection](src/provider.rs), [Codex transport](src/codex.rs), [Claude Code and OpenCode](src/cli.rs) through a [restricted launcher](src/client.rs), an [MCP bridge](src/bridge.rs) with its [stdio server](src/mcp.rs), [HTTP model APIs](src/llm.rs) over [loopback and TLS HTTP](src/http.rs), [API keys](src/keys.rs), [shared proposal checks](../src/design/proposal.rs) |
| Live simulation | [Pin inspector](src/canvas/live/inspector.rs), [schematic interaction](src/canvas/live.rs), [circuit audio](src/canvas/buzzer.rs) |
| Wiring | [Canvas edits](src/canvas.rs), [geometry](src/canvas/geometry.rs), [drawing](src/canvas/paint.rs), [shared validation](../src/design.rs) |

The root Cargo commands cover the engine. Run the desktop tests separately
from the repository root with `cargo test --manifest-path rust-ui/Cargo.toml --locked --offline`.
Append a test name or substring such as `wiring` to narrow the run.
[Headless UI tests](src/tests.rs) use temporary sketchbooks and scripted replies.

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

The [assistant icons](assets/providers) are 64 px renders of ten SVGs from
[Lobe Icons](https://github.com/lobehub/lobe-icons) 1.107.0, made with
`rsvg-convert`. Single-color marks are tinted light gray for the dark theme.
The files are MIT and keep their [license](assets/providers/LICENSE). The
logos remain trademarks of their owners and only identify each backend.
Review each owner's brand terms before any redistribution. eframe's existing
PNG decoder reads them, so no dependency was added.

**Other folder…** uses the Linux desktop FileChooser portal and the configured
folder chooser. The [embedded helper](src/folder.py) runs only on request
with the system Python 3 in isolated mode. It uses GNOME's maintained
[PyGObject](https://pygobject.gnome.org/) bindings for GLib/GIO and Flatpak's
[libportal](https://github.com/flatpak/libportal) 0.10+ with the Xdp 1.0
typelib. Tested with python-gobject 3.58.1, libportal 0.11.0 and
xdg-desktop-portal 1.22.1 on Linux. These are optional host packages, loaded
by the helper and excluded from the binary. PyGObject is LGPL-2.1-or-later
and libportal is LGPL-3.0-only. Review notices, source and relinking
requirements before redistributing any libraries.

## Run

From the repository root, explicitly prepare the locked packages once on an
online development host. The application itself does not fetch packages.

```sh
cargo fetch --manifest-path rust-ui/Cargo.toml --locked --target x86_64-unknown-linux-gnu
cargo build --manifest-path rust-ui/Cargo.toml --release --locked --offline
./rust-ui/target/release/siflux
```

On Linux Wayland the desktop requests nonblocking buffer swaps to keep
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
when missing. Use a separate trusted book for each instance. It takes a
directory lock; never run two app instances on one book. Copy trusted
sketch directories into it with matching folder and main file names such
as `Pulse/Pulse.ino`. Keep backups.

On normal exit, SiFlux saves preferences in `.rust-preferences.json` in
the private sketchbook. Reopen with the same sketchbook to restore the
window size, panel visibility and divider positions, Files tree expansion,
Pin inspector or Files, output or serial view, replay speed and trace zoom.
Hidden panels retain their size. The window and panels fit within the
available space. Sketches remember the selected board. Each circuit saves its board profile.

Click the current board next to **Build** to open **Select board**. Filter by
**Arduino AVR** or **ESP32**, or type a board name, processor option or
profile ID. For example, `Nano old` finds the old bootloader variant.
Use ↑ and ↓ in the search field or click a model, then review its processor
and clock choices on the right. The check mark identifies the current board.
The drawings are illustrative. Use the circuit canvas for pin connections.
Choose **Select board** or press Enter in the search field to apply the
highlighted profile. **Cancel** or Esc keeps the original board. If a
connected pin is unavailable, the picker stays open and shows the problem.

To work without AI, select **Edit → Preferences… → Disable AI features**
and click **Apply**. The setting takes effect immediately and persists for
this sketchbook. SiFlux cancels Codex requests and agent verification,
clears chat and unsent messages, turns off Turbo and hides the sidebar,
review controls and related Dev previews. Startup skips account checks.
New sketches, circuits and examples omit `AGENTS.md`. Existing project
files and recovered drafts stay intact. Clear the checkbox to restore AI
with the previous panel visibility. AI is enabled by default, including
for older preferences that lack this setting.

The assistant panel remembers its backend, Agent or Chat only, model, reasoning level and Turbo. API keys are stored only if you choose to remember them, in a separate file.
Check Turbo before sending because it skips wiring review. Switching modes,
opening another project or starting a new chat still clears Turbo.
The preferences file contains no chat, pending actions or build approvals.
Delete it with SiFlux closed to reset these choices. If preferences cannot be read, SiFlux disables AI
and uses defaults for other settings. A forced exit can lose changes since the last normal exit.

**Edit → Preferences…** has a **Dev version** option. It adds a **Dev** menu
last in the top bar. Its **Previews** section shows sample visual scenarios
without changing the project, saving, building or sending anything:

- **Circuit diff** uses the RGB example with an added amber channel, a
  removed pull-up, moved parts and changed wiring.
- **Serial burst** streams varied sample lines at 115200 baud.
- **Build failure** shows a compiler log with the sample-only failure label.
- **D13 trace** replays the committed 2 Hz measurement.
- **Chat reply** shows a sample Codex conversation with a long reply and
  status line.
- **Source diff** shows a proposed sketch change.

**Dev → Restart app** persists preferences and a recovery draft, then
relaunches the executable path used at startup so a rebuilt local binary is
loaded. Restart stays unavailable while a build, simulation or Codex request
is active.

**Tools → Simulator setup → Setup details** shows your project and simulator folders.
To use an existing trusted SiFlux Uno installation, set `M1A_HOME` before launch
to the absolute folder containing `arduino-cli` and `ready`. Unset it to restore the default.

### Offline simulator setup (Linux x86-64)

1. Choose **Tools → Simulator setup → Local files** and **Copy download list**.
   The [full list](../tools/uno-offline.txt) includes exact filenames, URLs and SHA-256 hashes.
   Simulator updates need only the first archive.
2. On a connected computer, download the listed archives directly from Arduino and GitHub.
   Save them together using the exact filenames, including `simavr-1.7.tar.gz`.
   Leave them compressed. Transfer the folder by USB if needed.
3. Click **Browse…** to select the folder on the target computer, or type its absolute
   path if the system chooser is unavailable. Then click the install
   or update button. Use a real folder and regular files without symbolic links.
   The installer checks the pinned hashes and stops on missing or invalid files.
   It does not download replacements in local mode. Reopening setup restores the default mode.

You still need the [Linux prerequisites](../M3.md#uno-tool-setup) on the target computer.
Manual downloads let you inspect the archives before installation. You still need to trust
SiFlux and its installer. The hash checks verify that the files match this release.


**File → Open…** (Ctrl+O) lists the active sketchbook. Type to filter names
without matching case. Use ↑ and ↓ to select a sketch and Enter to open it.
You can also double-click a row or select it and click **Open**. **Current**
marks the saved sketch in the editor. Esc cancels. Reopen the dialog to
refresh the list after changing folders on disk.

To bring in a copy, close other editors and choose **Other folder…**.
Select the private sketchbook containing your sketch folders in the system
chooser. SiFlux lists the sketches automatically. Cancelling preserves your
search. Only local folders are supported. If the chooser is unavailable,
check the portal and [optional host packages](#dependencies).
**← Sketchbook** returns to your previous search and selection. **Open copy**
reads the selected project and leaves the original in place. Press Ctrl+S
to save the copy in your active sketchbook.

- In **Files**, right-click a file to open it or use **Copy** to copy its
  current contents as text. **Copy Path** uses the saved sketch folder and
  becomes available after the first save. **Copy Relative Path** copies
  the filename. New or renamed paths may only exist after the next save.
  Ctrl-click toggles individual files. Shift-click selects a range from the
  last plain or Ctrl-click, and Ctrl+Shift-click adds a range. These gestures
  leave the current editor or canvas open. Right-click a selection to copy
  its paths in tree order, one per line. A plain click opens one file and clears the
  group. Opening `circuit.json` keeps **Files** visible beside the canvas.
  Right-click the folder or empty space to expand or collapse the tree or
  create a file. A mint robot marks `AGENTS.md`. Headers and C++ sources
  also support **Cut**, **Rename** and **Delete**. Deletion requires confirmation.
  After **Cut** or **Copy** on a single header or C++ source, right-click
  the folder, empty space or a file and choose **Paste As…** in the same
  sketch. Give the file a new name. Cut moves the file on confirmation,
  while Copy duplicates the contents captured when you copied it.
  Save to apply changes on disk. Update any affected `#include` lines manually.
- **File** creates, opens and saves projects in this book. The **+** beside the editor tabs adds
  headers, C++ sources or project instructions. In **New file**, type the full
  name and press Enter to create it or Esc to cancel. Filename errors appear
  below the field. Ctrl+S saves, Ctrl+Shift+S
  saves a new copy, the magnifier or Ctrl+F opens search, F3 repeats, Ctrl+G navigates to a
  line, Ctrl+Z undoes typing and Ctrl+W closes the active editor.
  After 700 ms without further edits, SiFlux saves a local plaintext recovery draft.
  SiFlux automatically opens an available draft
  as an unsaved copy at startup. With unsaved changes,
  **Save and quit** saves the project (asking for a name when it is new)
  and **Don’t save** keeps a recovery draft without updating the project. Both exit
  SiFlux. **Cancel** returns to the app. The quit dialog shows save
  and recovery errors without repeating unrelated status messages. Closing during active work warns
  that operations will be cancelled. If a save is interrupted, preserve and inspect
  the project, `.siflux-stage` and `.rust-draft*` before making further
  changes. Save publishes an entire
  replacement directory. Original inode numbers, modes and file
  metadata are not retained. Shared writers and network filesystems are
  unsupported. Bounded local file operations can still stall on slow disk.
- **File → New circuit** or Ctrl+Alt+N uses the selected AVR or ESP profile.
  **Project → Add wiring to sketch** keeps existing files and the selected board. **Tools → RGB example** or Ctrl+Shift+N opens the populated demo. The **Tools** menu also lists the bundled GPIO examples for LED output, pull-up and pull-down buttons, switches and two-button control.
  Follow the [circuit editing walkthrough](../M4.md#create-a-custom-circuit).
- **Right-click the board body → Add pin…** on any AVR or ESP circuit.
  New boards show the supply and ground terminals. Type a pin name such as
  `D53`, use ↑ and ↓ and press Enter, or click a result. Pins are placed
  automatically. Read each family in numeric order down the left column
  and then down the right. The newest pin is highlighted briefly.
  Hold Shift while choosing to add another pin without reopening the menu.
  Starting from a component terminal and then adding a board pin connects
  the two in one undoable edit. Esc cancels the picker.
- Right-click a board terminal to **Hide pin**. Only unwired pins can be
  hidden. Disconnecting leaves a terminal visible. Adding pins or moving
  connected parts can change the layout. Ten terminals fit before the board grows.
  Analog and digital aliases share a slot. Hide an unwired alias before
  choosing its other name. The [Pin inspector](#pin-inspector) retains
  the full catalog. **Reset view** fits the drawing.
- [Compact symbols](BOARD_SYMBOLS.md) apply when older version 2 drawings
  open. Check the new wire paths and clearance around the board. Saved
  visible pins use an optional `board_slots` field which older editors
  may reject. Switching to a different pin catalog resets visibility and
  keeps compatible wires. Switching between matching catalogs preserves
  visible pins.
- Drag parts from the library, double-click or use Enter to place them.
  R rotates during placement or movement. Esc cancels. Select with a
  rectangle, Ctrl or Shift. Use Ctrl+C, Ctrl+X and Ctrl+V within the
  circuit, Delete to remove and Ctrl+Z to undo. Middle-drag or hold Space
  and left-drag to pan. Scroll to zoom around the pointer.
- Double-click a name or value on the canvas, or use **Properties** to
  apply a preset, color or value to same-kind selections. Type `4.7k` or
  `4700` for 4.7 kΩ. Enter applies and Esc cancels. Click two pins to
  toggle a wire. Uno 5V and 3V3 connections are bright red and Uno GND
  connections are gray. Each signal gets its own muted color, shared by
  its branches and junctions. The dashed preview updates when it snaps to
  another pin. Signal colors are assigned on load and may change on reopening
  after edits. On dense plans, similar shades can be hard to distinguish.
  Right-click a component for Cut, Copy, Paste, Rotate, Delete, Undo and
  Select all. Clicking a selected part this way keeps the group selected.
  With a selection, right-click anywhere on the background to open the
  same menu and trace every selected component. With nothing selected,
  the menu offers Paste, Undo and Select all. Pasting from the menu places
  the copy near the pointer.
  Right-click a pin or junction and choose **Remove wires** to disconnect
  its direct wires together. One Undo restores them.
  Follow the straight run across a
  small gap at a crossing. A dot marks a shared branch. Wired Ground
  symbols share Uno GND. Other connections require explicit pin pairs.
  Right-click any selected component to trace the connections of the whole
  selection. Right-click a pin to trace only its net. Hover over a wire for 150 ms to trace it
  directly. The highlight spreads along branches over 225 ms, holds still,
  then fades over 75 ms when the menu closes or you leave the wire.
  It shows connectivity only and does not indicate current direction.
  The [router](src/route.rs) reserves pin exits and keeps crossings away
  from bends where space permits. It can move an earlier wire to reduce
  crossings. Some wires may be absent or shift while **Routing…** is
  visible. Crowded plans can still have overlaps.
- During approved interactive simulation, hold a pushbutton, Shift-click
  to latch or release it, or click a switch. Pause and Resume keep the
  same run. Restart requests fresh approval. Stop ends the run.
- **Tools → Replay** uses committed 1 Hz and 2 Hz observations. Check
  **Pin inspector**, **D13 trace** and **Serial monitor**. Replaying
  captured bytes changes no measurement. GPIO panel levels and LED
  symbols are qualitative. No board port access or uploads.
- On Linux, **Tools → USB serial ports…** lists kernel-registered `ttyACM`
  and `ttyUSB` candidates. Choose **Refresh** after plugging or unplugging.
  A background scan reads sysfs metadata only, with no idle polling, device
  opens or USB probes. It examines up to 4,096 tty entries and 128 candidates
  and flags incomplete results. The displayed path is inferred from the tty
  name. It does not establish access, availability or board identity. Driver
  and USB serial number may be missing, and serial numbers can be duplicated.
  **Monitor…** opens a physical serial session after separate local
  confirmation of the port, baud rate and confirmation that opening can reset
  the board. The session is read-only unless TX is explicitly enabled in a
  separate checkbox. A single-use approval expires after 30 seconds.
  Close other serial tools first. Monitor and upload hold a per-device
  SiFlux lock and block ordinary new opens with Linux `TIOCEXCL`. They
  check visible `/proc` descriptors for existing holders before opening
  and before configuring the port. Linux can hide earlier readers or
  allow privileged opens. If busy, close the other client and start a
  fresh review. After a monitor crash, refresh the inventory, verify
  the board and approve a new session. No port selection persists.
  Hardware reset behavior and unplug timing remain unqualified.
  Run the fixture tests
  from the repository root with
  `cargo test --locked --offline --all-features desktop::ports` and
  `cargo test --manifest-path rust-ui/Cargo.toml --locked --offline usb_inventory`.
- Linux classic AVR builds record a versioned `firmware` object in the
  run’s `build.json` alongside the source and tool identities. It describes
  application flash only, with a zero-based, end-exclusive byte range,
  original HEX and binary SHA-256 digests, and no chip erase. Preparation
  accepts contiguous checksummed HEX data matching the simulation binary
  up to the profile application limit, including segment or linear address
  extensions on Mega profiles at 64 KiB boundaries. A failure records
  `firmware_error` instead and leaves compilation and simulation available.
  Only completed runs are candidates. The record grants no device access.
- Linux ESP32 builds record a versioned `firmware` object with four flash
  regions: the bootloader at `0x1000` on classic ESP32 and ESP32-S2 or `0` on
  ESP32-S3, C3 and C6; the partition table at `0x8000`; the pinned
  `boot_app0.bin` OTA data at `0xe000`; and the application at `0x10000`.
  Each region carries a half-open byte range and SHA-256 digest, with no chip
  erase. Preparation rejects mismatched chip IDs, image digests, OTA data,
  partition layout, region sizes or application bounds. A failure records
  `firmware_error` and leaves compilation available; simulation still
  requires valid regions. Only completed non-simulation runs supply upload
  bytes. The record grants no device access.
- The Linux engine prepares a single-use, 30-second approval for a
  reset-capable open and upload. It requires explicit local confirmation of
  the board, USB location and exact image or four-region ESP32 manifest.
  Revalidation checks the firmware and pinned USB and tty directories.
  Incomplete scans, ambiguous bridges, changed connections and lock
  contention require a new review. A single bridge without a serial number
  still requires physical identification by the operator. The advisory USB
  directory lock coordinates cooperating clients only. Close all external
  monitors first. Linux TIOCEXCL prevents subsequent unprivileged opens but
  cannot evict an existing reader. SiFlux keeps the original tty descriptor,
  controls DTR/RTS and relays bytes through a local pseudoterminal. AVRDUDE
  and esptool never open the physical port.
- **Upload** in the toolbar or **Project → Upload…** (Ctrl+U) starts a
  physical upload review for classic serial-bootloader AVR boards or the nine
  ESP32 profiles. The desktop reuses the last successful compile-only image
  in memory if the complete project and board still match. Otherwise it
  builds the current snapshot through the usual trust check. Failed builds
  and simulation results supply no upload bytes. The desktop never reloads
  firmware from editable history or a project path.
- Choose **Review…** beside a USB port. Check the board, processor, USB
  location, serial number if available, application size and both SHA-256
  digests on AVR, or all four region offsets, sizes and SHA-256 digests on
  ESP32. **Change port** discards the selection. Check the confirmation
  box and click **Reset and upload** to replace the sketch. Stored build trust
  never skips this step. An incomplete scan blocks selection. Refresh after
  fixing a connection or driver issue. Escape cancels the current step.
  During an active upload job, closing the window requests cancellation
  and keeps the result visible. The operator controls are unavailable to agents.
  Reproduce headless widget checks with
  `cargo test --manifest-path rust-ui/Cargo.toml --locked --offline upload`.
- Linux x86-64 upload preparation targets Arduino AVR 1.8.8 and AVRDUDE
  8.0.0-arduino1. The adapter expects `bin/avrdude` and `etc/avrdude.conf`
  under `data/packages/arduino/tools/avrdude/8.0.0-arduino1` in the private
  tool folder. For a new installation, provision the
  [pinned Arduino archive](../REVIEW.md#linux-avr-application-uploader-candidate)
  separately. Verify the archive digest, then copy its `bin`, `etc` and
  license into the version directory, keeping the binary executable and
  the tree private. There is no automatic download or system fallback. The engine stages pinned copies and the
  approved HEX in a private directory. It requests application flash only
  at 115200 baud with auto-erase disabled and default verification enabled.
  The Uno uses the Arduino protocol and Mega 2560 uses Wiring.
  Progress covers preparation, write with verification, and report checking.
  A successful tool report requires a zero exit and the full verified byte
  count. It supplies no independent readback or bench evidence. Cancellation,
  disconnect, timeout (120 seconds), lost output or failure after launch
  leave the write uncertain. Never retry automatically.
  Reproduce the fake-process checks from the root with
  `cargo test --locked --offline --all-features avrdude`. With an approved
  [pinned installation](../REVIEW.md#linux-avr-application-uploader-candidate)
  in `M1A_HOME`, the opt-in `cargo test --locked --offline --all-features
  pinned_mega_on_pseudoterminals -- --ignored` runs actual AVRDUDE against a
  simulated Mega bootloader without touching physical ports.
  For ESP32, the engine uses the pinned esptool 5.3.1 already installed by
  `tools/esp32_setup.py` at
  `esp32/data/packages/esp32/tools/esptool_py/5.3.1/esptool`, checking its
  SHA-256 before staging a private executable copy with the approved regions.
  It writes all four regions with `write-flash -z`, keeping flash mode,
  frequency and size at 115200 baud. `--before no-reset` and `--after
  no-reset` leave reset control in the parent’s PTY relay, which uses the
  classic DTR/RTS EN/IO0 download sequence and a hard reset after
  verification. Success requires a zero exit and four
  `Hash of data verified.` report lines after stripping ANSI formatting.
  A failure once esptool starts — cancellation, disconnect, timeout (360
  seconds), lost or truncated output or a short report — leaves the write
  uncertain. Never retry automatically. Wait for cancellation to finish
  and the port to be released. Reidentify the board and USB connection.
  For recovery, review the complete known-good image and its hashes again,
  then explicitly approve a new upload. Check all four verification results
  and confirm the running sketch separately with a fresh serial session.
  If the cable was removed, refresh the port list and recheck the device
  even when Linux reuses the same tty name.
  After a crash follow [Upload recovery](#upload-recovery).
  [One CP2102 ESP32 recovered after cancellation, physical removal and forced process termination](../ROADMAP.md#m5a--early-physical-uno-and-esp32).
  With unprivileged Linux namespaces and trusted `/usr/bin/python3`,
  test process cleanup without hardware using
  `cargo test --locked --offline --all-features killed_client_stops_tool_and_descendant -- --ignored`.
  Exercise this path without hardware from the repository root with
  `cargo test --locked --offline --all-features --lib esptool_cancel_after_launch`.
  To simulate replacement during upload at the same tty path, run
  `cargo test --locked --offline --all-features --lib esptool_rejects_replaced_tty`.
  Classic auto-reset wiring is assumed;
  native USB Serial/JTAG and USB CDC ports remain
  unqualified. Reproduce fake-process
  checks from the root with
  `cargo test --locked --offline --all-features esptool` and manifest checks
  with `cargo test --locked --offline --all-features firmware_manifest`.
  The [first physical Mega run](../ROADMAP.md#m5a--early-physical-uno-and-esp32)
  used the shared engine with separate operator consent to check a marker
  on the same connection. The AVR desktop upload path verifies application
  flash only. One classic ESP32 with a CP2102 passed four-region verification
  and a serial marker check using the [UART fixture](../fixtures/esp32-upload.ino).
  On that board the release GUI also displayed live markers in read-only
  mode and released the port on Disconnect. During live monitoring the
  toolbar shows the byte count and hides replay and baud controls. Select
  the baud before connecting. A separate physical TX session on the same
  board passed the [M5a echo checks](../ROADMAP.md#m5a--early-physical-uno-and-esp32).
  To reproduce with authorized hardware, upload the [echo sketch](../fixtures/esp32-echo.ino),
  then choose **Tools → Connect serial monitor** at 115200 baud. Select
  **Monitor…**, enable **Allow sending messages (TX)**, verify the board
  and settings, then connect. Send `ping-6273` with LF. The reply includes
  a sequence number, `[9]` and the original text. Disconnect after testing.
  To reproduce the handoff on the same ESP32, prepare the UART fixture
  in the editor and click **Upload** with the echo monitor connected.
  SiFlux releases the monitor before the build prompt or port picker.
  Cancelling leaves the port closed. After verification, reconnect with
  fresh approval at 115200 baud and TX off. Check for repeated
  `SiFlux ESP32 serial v1` messages. This passed on the CP2102 board.
  See [Serial receive bursts](#serial-receive-bursts) for high initial
  byte counts. Uno checks remain open.
  To repeat the idle unplug test, use the echo sketch above. Connect
  read-only and wait for the byte count to stop changing. Unplug USB
  while monitoring with no upload in progress. Check for **Disconnected**
  and a released port. Replug into the same socket and verify the monitor
  stays disconnected. Recheck the device, reconnect with TX enabled,
  inspect the input before sending with LF and check for a fresh reply.
  [Recovery passed on the CP2102 board](../ROADMAP.md#m5a--early-physical-uno-and-esp32).
  When automating input, allow the virtual keyboard to initialize.
  Immediate typing dropped the first character in the input field.
  Checking the field before sending confirmed an exact echo.
- To send text to a simulated AVR, use **File → New circuit** or
  **Project → Add wiring to sketch**. The board can run by itself. For an
  echo test, put `Serial.begin(9600);` in `setup()` and
  `if (Serial.available()) Serial.write(Serial.read());` in `loop()`.
  Start the trusted circuit with F5, open **Tools → Serial monitor**,
  type in the bottom field and press Enter or click the send arrow.
  Select LF (default), CR, CRLF or **No ending**. Each message can contain
  up to 255 UTF-8 bytes including the ending. The monitor shows only
  sketch output. Queuing input does not confirm that the sketch read it.
  Stop discards pending input. Replay, sampling and fixed D13 checks are
  read-only. Older simulators need **Tools → Simulator setup → Update simulator**
  to receive input. No physical port is opened.
- **Tools → Run history** lists desktop attempts by project, newest first.
  Hover a name for its full run ID. Check **Keep** to protect an attempt
  across restarts. At 64 attempts the next desktop build removes the oldest
  unchecked entry, including failed or interrupted attempts. If all 64 are
  kept, uncheck one before retrying. Stop active builds to manage history.
  Linux desktop builds use the private `desktop-history` folder in the tool
  directory. Existing `runs` and protocol evidence stay separate and untouched.
  Failed runs open Build output automatically.
- In **Tools → Serial monitor**, hover over the double chevron, clock, overlapping
  pages or trash can for the control name and description. Pale blue indicates
  an active toggle. Turn off **Autoscroll** to read earlier
  lines. Search filters lines as you type, ignoring case. The **×** inside
  the search field clears the filter and keeps the field focused. **Copy output** copies all displayed lines, including any
  timestamps. **Clear output** hides bytes received so far and leaves
  new output visible. **Replay 8N1** restores the retained bytes. The
  byte and omission counts still describe the original capture.
  Choose one of 36 baud presets from 50 to 4,000,000 or enter a positive
  whole number up to 4,294,967,295 in **Custom baud** and press Enter or
  **Apply**. The rate is saved on exit. It controls replay and estimated
  timestamps only. The sketch sets the simulated UART rate.
  **Timestamps** estimates each line’s start in seconds from byte zero
  at the selected baud rate, assuming continuous 8N1 transmission.
  The capture contains no per-line timing or idle gaps.
- On Linux the Rust desktop looks for Uno tools in
  `${XDG_DATA_HOME:-$HOME/.local/share}/SiFlux/Uno`. An explicit
  `M1A_HOME` takes priority even when invalid. At startup SiFlux checks
  the installed simulator locally. Missing or outdated tools open
  **Tools → Simulator setup** unless a pending dialog or recovery
  takes priority. AVR interactive runs check compatibility before approval. ESP tool checks run after approval.
  See [Uno setup](../M3.md#uno-tool-setup) for Linux x86-64 prerequisites.
  Choose **Install Uno tools** for a fresh installation (up to 78 MB)
  or **Update simulator** for an existing toolchain (up to 3.3 MB).
  Only the explicit setup buttons can initiate downloads. Close the
  dialog after setup and start the build separately. Keep incomplete
  or damaged installations intact and select a fresh destination.
  Ctrl+B builds. For plain sketches, F5 checks D13 over four virtual seconds
  on [all 19 AVR profiles](../M3.md#avr-build-targets).
  All nine [ESP profiles](../M3.md#experimental-esp32-run--check) also support
  F5 with a separately installed Espressif QEMU observer, plus **Project → Run live** (**Shift+F5**) for interactive live simulation with the Serial monitor (live UART0 output on all nine profiles and live bidirectional UART0 RX/TX on `esp32`, `esp32cam`, `nodemcu-32s`, `esp32doit-devkit-v1`, `lolin32`, `esp32s3`, `esp32c3`, and `esp32c6`; call `Serial.setRxFIFOFull(1)` on `esp32c6` for immediate single-byte RX; `esp32s2` is TX-only). Use the
  [GPIO13 example](../fixtures/esp32-gpio13.ino) in simulation only.
  The check measures GPIO13 output and enable registers after a boot
  allowance. Pin routing and physical levels are unverified. S2 uses a separate
  experimental machine with the S3 CPU model and limited peripherals.
  Install it with `python3 tools/esp32_qemu.py /absolute/cache --s2` from
  the repository root after caching the pinned inputs listed in M3.
  Older installations need the C6 ROM upgrade described in M3.
  Choose the board and processor in **Select board**. On Mega, the
  check observes PB7 and captures serial output from UART0 only.
  On Leonardo and Micro, D13 is PC7. Use `Serial1` (UART1) for captured
  output. USB `Serial` has no host, so a sketch waiting in `while (!Serial)`
  may never reach the code under test.
  Older installations offer **Install AVR sketch simulator** in
  **Tools → Simulator setup**. This can download 3.3 MB of pinned simavr
  source and builds a separate observer. Fresh installations include all five
  processors. All 19 AVR profiles support wiring and interactive pin sampling. Esc clears active inspection before cancelling and F8 navigates
  to a retained diagnostic. **Project → Sample pins and UART** uses
  host-time observations. The trust dialog lists filenames. Review the
  code in the editor and verify the selected board before
  approving a run. **Build once** or **Run once** approves only this request.
  **Trust and build** or **Trust and run**
  also remembers the current project version and board across restarts for
  manual builds, simulation and sampling. Changing any file, wiring or the board
  invalidates a pending approval. Returning to
  the remembered version restores trust. Each project name has one record
  in the private sketchbook, including Untitled. **Project → Forget project trust**
  clears it. Agent requests still require separate approval. No sandbox for
  untrusted firmware.
  Only firmware enters the build. Project instructions are excluded.
- **Edit → Review edits** accepts offline project replies
  for review, rejection, acceptance and undo. For example, try this in a
  new sketch. The summary and both source versions appear before applying.

```json
{"summary":"Add a comment","files":[{"name":"Untitled.ino","text":"// Example\nvoid setup() {}\nvoid loop() {}\n"}],"parts":[],"remove":[],"disconnect":[],"connect":[],"action":"none","contact":0}
```

### Serial receive bursts

The Linux physical monitor counts every byte returned by the tty.
**RX exceeded baud rate** means the session total exceeded the nominal
8N1 capacity since opening (baud × seconds ÷ 10), plus 5% and 4,096 bytes
for rate variation and queued input. The warning stays with the capture.
It can also appear with a buffered or native USB device. Slower bursts
can go undetected. The monitor keeps repeated records within its usual
1 MiB history. The omitted count describes history eviction only.

To reproduce on the tested ESP32, upload the
[sequence sketch](../fixtures/esp32-sequence.ino) with no external wiring.
Leave the port closed for about 11 seconds, then connect read-only at
115200 baud and observe for five seconds. Each 24-byte record contains
`SF`, a hexadecimal sequence number and decimal device milliseconds.
Look for repeated pairs and sequence gaps before interpreting the count.
The burst was intermittent. See the [Linux results](../ROADMAP.md#m5a--early-physical-uno-and-esp32).
Disconnect after the test.

### Request-driven ESP32 capture

For firmware you control, open the monitor before requesting a finite
batch and let the batch finish before disconnecting. This avoided repeat
bursts on subsequent opens of the tested CP2102. A boot fragment still
repeated on the first open after flashing. Preserve the raw capture and
check record IDs. Flushing the queue can lose valid bytes, and two
identical lines may both be intentional.

1. On an unwired test ESP32 Dev Module, build and upload the
   [capture sketch](../fixtures/esp32-capture.ino). This replaces the sketch.
2. Confirm the same board at 115200 baud, enable TX and select **No ending**.
   Only with this sketch running, send uppercase `G` once.
3. Look for nine `SF` lines sharing one eight-digit hexadecimal batch ID.
   The ten-digit decimal indices should end in `0 1 2 3 3 4 5 6 7`.
   Each line includes CRLF. Expect 216 bytes for the batch, excluding
   any earlier boot traffic. Check both copies of index 3.
4. Disconnect after the last line. Recheck the device and start a new
   session. Check for a quiet start and request a new batch. The ID
   increments unless the board resets. If the stream stays noisy or
   records are missing, stop and treat the capture as unreliable.

See the [Linux bench results](../ROADMAP.md#m5a--early-physical-uno-and-esp32)
for the limits of this workaround.

### Serial send limits and overflow

The physical monitor allows one pending send. Each send can contain
1 to 255 **bytes**, including the selected line ending. With LF, use
up to 254 ASCII characters. A completed write means the host accepted
the bytes. Check the board's reply separately.

To test recovery with the [ESP32 echo sketch](../fixtures/esp32-echo.ino),
enable TX at 115200 baud. Send 255 ASCII letters with **No ending**,
then one more letter with **LF**. This exceeds the sketch's 255-byte
line buffer across two valid sends. Expect `ERR too long`. Send
`recover` with LF and check for a numbered reply containing `[7] recover`.
Disconnect when finished. The [bench results](../ROADMAP.md#m5a--early-physical-uno-and-esp32)
also cover rapid batches. To check history rotation offline, run
`cargo test --locked --offline numbered_replies_retain_exact_tail`
from this directory.

### Serial display load

The monitor lays out the visible rows of the retained output. Search and
Copy still use the entire filtered output since Clear. Scrolling up lets
you inspect older rows. Toggle Autoscroll off and back on to resume
following the tail. Rows can still expire from the 1 MiB physical history.

For the [release benchmark](PERFORMANCE.md#serial-monitor), run
`cargo test --release --offline --locked serial_render_benchmark -- --ignored --nocapture`
here. This uses synthetic data without a port. For a physical test,
upload the [stream sketch](../fixtures/esp32-stream.ino) to an unwired
ESP32 Dev Module. Open a fresh 115200 baud monitor with TX enabled.
Check the initial count and any burst warning. With this fixture only,
send one uppercase `G` with **No ending**. Expect 9,216 numbered records
over about 96 seconds. Toggle timestamps, scroll back and resume.
From a quiet start, expect 1,105,920 bytes and a final line starting
`SF 9215`. Disconnect after the stream ends.

### Upload recovery

On Linux, reopen SiFlux with the same private tool folder after an AVR
or ESP32 upload crash. A background check uses the upload lock and
removes recognized temporary files in `.siflux-upload-v1`. A crash
during preparation alone needs no firmware warning. If writing could
have started, **Upload interrupted** appears after any existing dialog.
Treat the board's firmware as uncertain. **Acknowledge** clears the
warning and frees the staging folder. Closing without acknowledging
keeps the warning for the next launch. Neither action opens a port,
retries the upload or restores an approval.

Refresh the USB inventory, identify the physical board again, review
a known-good build and approve a new transfer. Check verification and
serial behavior separately. Never flash leftover files.

If recovery is unavailable, let any active job finish and restart.
If the problem persists, preserve the folder for inspection. Missing
or invalid markers, unexpected entries, links and unsafe permissions
can block cleanup. Use a fresh trusted installation if necessary.
Older unmarked `upload-*` and `esptool-upload-*` folders are untouched.
This check covers process termination with the tool storage intact.
It cannot detect every power loss or reconstruct a lost upload report.

Run the hardware-free tests from the repository root with
`cargo test --locked --offline --all-features restart_cleanup` and
`cargo test --manifest-path rust-ui/Cargo.toml --locked --offline upload_recovery`.

## Project libraries

Add Arduino libraries to one project without changing any other project.

- **Libraries panel.** Click the bookshelf in the left icon rail, press
  **Ctrl+Shift+I** or click **+** beside **Libraries** in **Files**. It lists
  this project's libraries and Arduino's catalog. See
  [Library catalog](#library-catalog).
- **Add your own.** Click **+** at the top of the Libraries panel, right-click
  the **Libraries** row in **Files** or open the **Project** menu, then choose **Add library from folder…** or **Add library
  from .zip…** and pick it in the system
  chooser. Picking the library's own `src` folder adds the whole library. A
  folder or archive that wraps the library in one more folder, as GitHub
  downloads do, also works. SiFlux reads the library off the
  UI thread, keeps `library.properties`, `keywords.txt`, license and readme
  files, sources (`.h .hh .hpp .hxx .inc .ipp .tpp .c .cc .cpp .cxx .S .s`)
  and examples, and reports how many other files it left out. `extras`,
  `docs`, `doc`, `test`, `tests`, `images`, `img` and hidden entries are
  skipped. Save to keep the library in the project.
- **Originals are read-only and shared.** The original goes into the
  sketchbook library store, `.siflux-libraries/<sha256>/files`, keyed by a
  digest of its sorted paths and contents. Opening a project verifies the
  digest. Library files open as tabs such as `Servo/src/Servo.h` with a lock
  in the tree and an **Original · read-only** banner.
- **Edit for this project.** Use the banner button or the library's context
  menu, or simply type in an original file and confirm **Make editable**.
  The project then keeps its own copy in `libraries/<folder>/`; other
  projects keep the original. **Don’t ask again until SiFlux restarts**
  skips the question. Changed files show an amber dot and the library shows
  **Edited · n**.
- **Compare and revert.** **Compare with original** opens a comparison tab,
  `Servo.h · diff` for one file or `Servo · diff` for the whole library. It
  shows original and project line numbers, removed and added lines, the
  changed characters within a replaced line, `+`/`−` totals and three lines of
  context. Click **⋯ n unchanged lines** or **Whole file** to see everything.
  In a library comparison, click a file header to open that file's
  comparison. **Copy patch** copies a unified diff for `git apply` or
  `patch -p1`, for example to send upstream. **Revert file** restores one
  file. **Revert all to original…** removes the project copy after
  confirmation. **Remove from project…** drops the library and its tabs; the
  store keeps the original for other projects. The tab updates as you edit.
- **Project files.** `siflux.lock` lists each library's folder, name,
  version and SHA-256 in folder order with stable formatting, so it diffs
  cleanly in git. Unedited originals are not copied into the project.
- **Builds.** Each build snapshot carries the current library text. The
  worker stages it under `work/libraries` and passes one
  `--library libraries/<folder>` per library to `arduino-cli`, whose user
  library folder stays empty. Libraries in `~/Arduino/libraries` are never
  used, so the same project builds the same way. Run records store each
  library's tree digest under `source_sha256` as `libraries/<folder>`.
  The trust prompt lists every library with its version and whether it is
  an edited copy, and repeats any include warnings below. Adding, editing or removing a library changes the trusted
  fingerprint. Projects without libraries keep their earlier fingerprints.
- **Assistants.** Assistants and MCP clients receive library names,
  versions and whether a copy is edited, never library sources, and cannot
  propose library edits.

SiFlux sets no size or count limits for libraries. It stops to ask before
adding a library that looks unusual: a file over 4 MiB, more than 64 MiB of
text, more than 10,000 files, more than 50,000 entries while reading (often
a parent folder chosen by mistake), files that are not UTF-8, or includes
to review. **Add anyway** adds it as is; **Cancel** adds nothing. Non-UTF-8
files are read as Latin-1 and saved as UTF-8, which changes non-ASCII bytes
in string literals. Library files over 2 MiB open in the editor only after
**Open anyway**. A whole build snapshot is bounded at 512 MiB.

Paths may use any characters except control characters and
`\ : * ? " < > |`; a name cannot start with a dot or space or end with a dot
or space. Folders with `.a`, `.so`, `.o` or similar files, or `precompiled`
or `ldflags` in `library.properties`, are refused because SiFlux does not
support them yet. Two paths differing only by letter case are refused. Links,
special files and unlisted folders under `libraries/` are rejected on import
and open. A missing original leaves an unedited library marked **Missing**;
right-click it and choose **Show in Libraries**, or add it
again from its folder or `.zip`, to restore it. An edited copy without its original still
builds but cannot be compared or reverted.

Library code runs inside the same unsandboxed local build as the sketch. A
static check flags absolute or `~` include paths, `..` includes that leave
the library or name a file it lacks, `<...>` includes containing `..`,
computed `#include` names, `#embed`, `__has_include` with such paths and
assembler `.incbin` or out-of-library `.include`. Flagged includes are shown
when a folder or `.zip` is added, counted in the status bar after a catalog
download, and listed in the trust prompt before each new
build; they do not block it, since you decide whether to trust the code. The
check strips comments and line splices first and is a review aid, not file
system confinement. Saved projects normalize sketch line endings, but
library files keep their bytes so digests match the original.

A `.zip` follows the same rules and gives the same digest as its unpacked
folder. SiFlux reads it in memory, writes nothing until the library is added
and never opens entries it leaves out. It refuses the archive if any entry
has an unsafe path or is listed twice, or if a file it would keep is a link,
is password-protected, uses a method other than stored or deflate, or does
not match its stated size and CRC-32. ZIP64 and multi-part archives are not
supported; unpack those and add the folder. Text over 512 MiB, the limit for
a whole build, is refused before unpacking so a small archive cannot fill
memory.

### Library catalog

The Libraries panel lists the project's libraries first, then the catalog,
most used first. Search by name, header (`Servo.h`), author or topic, or
narrow the list with the topic filter. Libraries not made for the selected
board are marked. Click a row to open it in place; click it again to close it.
While typing, the arrow keys open the next result and **Enter** opens the
first one, then adds the open one.

An open library shows its description, versions, board support, the libraries
it needs, how many others use it, and its license and website where known.
**Add** also brings in the libraries it needs unless you clear the checkbox;
ones the project already has stay as they are. Hover over a row and click
**+** to add its newest version directly. For a library already in the project
the button updates or changes its version, or restores a missing original. An
edited copy is never replaced: revert or remove it first.

Once a library is in the project its row also offers **Files**, **Edit** (or
**Compare**), and **⋯** for reverting, copying its name and removing it.
Every header shows a `#include` snippet with **Insert** (for installed
libraries, adding it to the main sketch after the last include outside `#if`
blocks) or **Copy** (for catalog libraries, copying the `#include` line).
**Examples** and **Details** start collapsed so the open row stays uncluttered;
examples open read-only in the editor and the website opens in your browser.

- **Network.** SiFlux goes online only when you choose **Download catalog**,
  **Refresh** or add a library, and only to `downloads.arduino.cc` over
  HTTPS. Opening the panel, searching and builds stay offline. Requests carry
  the file name and the user agent `siflux`, nothing about your project.
- **Checks.** The list must carry Arduino's signature, checked against a key
  built into SiFlux, each time it is downloaded or opened. An older list never
  replaces a newer one. Every library must match the size and SHA-256 in that
  signed list, then passes the same checks as a local `.zip`. The signature
  shows the list is Arduino's. It does not mean Arduino reviewed the code.
- **Storage.** The list is about 6 MB, kept in the sketchbook as
  `.siflux-catalog`. Delete it to remove the catalog.
- **Questions.** Very large files and text that is not UTF-8 ask before
  adding, as for folders. A failed or cancelled download adds nothing.

Dependencies follow the versions a library asks for, including conditions
such as `>=1.2.0 && <2.0.0`. Names missing from the catalog, often libraries
that come with a board such as `Wire`, are listed for you to check. Files in
`extras` are left out, so the few libraries that include them, such as
LibPrintf, do not build yet.

Not yet available: adding libraries from an `#include` or build error, per-library
flash and RAM sizes, build-time `#define` options, excluding files from a
build, three-way merge on update and opening library examples as projects.

## Pin inspector

Open **Tools → RGB example** and select **Pin inspector** in the left icon rail.
Hover over an icon to see its name. The chip opens **Parts** while editing
wiring, the monitor with a square pulse opens **Pin inspector**, the folder
opens **Files** and the bookshelf opens **Libraries**.
Click the active icon to close its panel. The icons stay in place. Click an
available icon to reopen the panel at its previous width.

In **Design**, rows show the expected Arduino modes derived from
validated wiring. Search by pin, component, type or mode. Filter to **Outputs**
and search for `green` to find D12. Expand the row to see the LED and the
resistor terminal directly wired to D12. **Unwired labels** counts board
labels, including analog and digital aliases that may share a physical pin.
An incomplete circuit can still show connections and the wiring issue.

- Hover a row to trace its direct net. The blue outline identifies the
  associated component even when a resistor separates it from that net.
  A colored dot identifies an LED’s configured color.
- Click a row to expand it. Double-click or use **Locate** to center the
  schematic. Right-click to copy the pin name. Click a wire or connected
  component label to reveal the matching entry. Double-click a component
  label to edit it. Pin clicks still create wires.
- **Analog** and **Free placement** are on the circuit toolbar. Wiring
  messages appear over the canvas without moving the pins. Scroll the
  toolbar horizontally if needed.
- During an approved [live simulation](#live-adc-and-buzzer), the same
  sidebar shows sampled GPIO levels and ADC estimates. Expand a digital
  input for its control. **Undriven** means the output enable bit is clear.
  A pulse can occur between samples. No timing verdict follows from these rows.
- Esc clears an active inspection or search first. Esc with no active
  inspection cancels a run. **Stop** remains available throughout.
  **Tools → Replay** opens the recorded trace separately from the current
  wiring. Use **Open trace** to return to it. **Previous snapshot** marks
  results from a different project revision or board.
- Star a board pin and choose **Watch** to focus on it. The desktop saves
  up to 64 stars keyed by board profile and pin, along with collapsed
  groups, in local preferences. These choices leave the project unchanged.
  Watched channels get first priority when a new capture arrives.
- **Wiring checks** shows the engine's validation issue and offers **Locate**
  when the message identifies a known endpoint, pin or part. Advisory checks
  flag direct GPIO-to-LED-to-ground paths without a resistor, shared AVR UART
  pins, restricted ESP ADC inputs and sampled directions inconsistent with
  the wiring. Initialization can cause temporary warnings. These checks do
  not read source code or change run eligibility.

## Logic analyzer

Try **Tools → Replay 2 Hz → Logic analyzer** in the bottom panel. Click
**Rise** to place A on the next rising edge, then click another edge to
measure the interval. During a run, expand or right-click a captured pin and
choose **Show in logic analyzer**. The inspector also has **Open logic analyzer**.
Replay stays separate from the open circuit. Its trace summary shows frequency
and duty cycle. Hover over those values for period, HIGH time and clock rate.
When the sidebars leave less than 620 points in the middle, the capture
panel spans the bottom of the window so the toolbar stays accessible.

- **Signals** selects up to eight lanes. Click a lane label to choose the
  digital trigger or measurement channel. Hover across a waveform to read all
  lanes at that time. Blue traces show solver inputs in millivolts on a
  0–5 V scale. Digital outputs with no drive have no level drawn.
- Wheel over the plot to zoom around the pointer. **+** zooms around A
  when A is visible, so a trigger near either end stays in view. Use **−**
  to zoom out and drag horizontally to pan. Click to place alternating
  **A** and **B** cursors. Shift bypasses snapping to nearby digital edges. **Clear** removes both and disarms the
  trigger. **Fit** resets the time range and resumes following.
- **Hold** freezes the view while recording continues. **Follow** returns
  to the latest capture. **Pause** in the simulation controls pauses the
  simulation itself. **Rise** and **Fall** hold on a new observed edge during
  capture, or find the next edge after A in recorded data.
- The readout uses the last complete rising-to-rising interval in view,
  limited to the cursor range when both are set. It reports frequency,
  period, HIGH time and duty cycle, or one complete pulse width when
  available. Hover over the readout for source, clock, record count and gaps.
  Timing requires a continuous simulated interval with known drive and
  no failed or truncated capture. The analyzer never scores a run.

**Capture sources.** The current AVR interactive worker reports wired PIN
and DDR changes at instruction boundaries in simulator cycles. ADC values
are the solver stimulus at those boundaries, with a 100 µs solver step.
Events inside a single instruction may be missed. Older compatible workers
still run with host sampling. **Tools → Simulator setup → Update simulator**
offers the optional side-by-side update for cycle capture and can download
source after approval. No update is needed for replay.

Interactive ESP, older AVR and **Project → Sample pins and UART** use
**HOST** microseconds from the first ready poll. Sampling includes unassigned
GPIO for the pin test. Unwired levels may float. Host observations may repeat
or miss transitions and the ADC estimate is the last row of the most recently
queued block. Pauses and poll intervals above 50 ms break the trace. Only
cursor distances are available as host timing. Fixed D13 and GPIO13 checks
and **REPLAY** use the existing bounded trace window of up to 256 events.
Omitted events mark the capture incomplete.

The [recorder](../src/desktop/capture.rs) retains up to 65,536 records per
interactive run. Overflow marks the capture incomplete and leaves simulation
running. Starting another operation replaces the capture. **CSV** and **VCD**
export the selected lanes and visible time range to the private **Signal
captures** folder in the sketchbook. Each format has 16 sequential file slots
and a 16 MiB limit per file. Move older files out to free slots. Existing files
stay intact. The header carries the time base, backend, input digest (snapshot
or replay measurement), range and coverage. CSV uses native ticks, a gap flag
and empty unknowns. VCD uses picoseconds, unknown bits and 16-bit mV buses.
A zoomed virtual trace can start with a held value labeled with its source tick.
Host export preserves the original polls. These are simulation observations
without bench or electrical qualification.

## Analog simulation

Select Uno, choose **Tools → Analog example**, then **Analog** on the
circuit toolbar. The example connects a 10 kΩ potentiometer across 5 V and
ground, with its wiper connected to A0 and a 1 µF capacitor to ground.
At the midpoint, **DC** gives 2.5 V and an ideal ADC code of 512.
Switch to **Transient** to see the capacitor charge over 10 ms.
The two 5 kΩ halves in parallel give a 2.5 ms time constant. Drag the
cursor to that time to see about 1.58 V. Select a node or branch to plot
voltage or current. Change the wiper to run again.

The [solver](../src/design/analog.rs) works offline with any version 2
custom drawing within its limits. It runs on demand in a worker thread.
It uses no compiler, firmware, external simulator or physical device.
The standalone AVR readout uses an ideal 10-bit converter with the board supply as its reference. For ESP GPIO nets between 0 V and 3.3 V, the readout lists each mapped `GPIO`, ADC unit and channel with an idealized 12-bit estimate `round(v / 3.3 × 4095)` clamped to 0–4095. This is not a calibrated ESP ADC transfer function: attenuation, reference tolerance, noise and nonlinearity are unmodeled. Voltages outside 0–3.3 V display an `outside 0–3.3 V` warning and no estimate. Nets without a mapped ADC GPIO show no ADC note. Multiple mapped ADC GPIOs on one net are all listed. See the [ESP ADC mapping](../M4.md#esp-standalone-analog-inputs).
Editing clears the analysis. Controls and samples are temporary.
The ESP mapping keeps physical ADC capability separate from installed-driver availability. The Arduino-ESP32 3.3.12 driver configured for ESP32-C3 leaves ADC2 force-use options unset and restricts ADC2, so GPIO5 shows `ADC2 ch0 · Firmware ADC2 restricted by installed driver` in pin descriptions, editor hints and Analog readouts while retaining its mapping and idealized estimate. C3 ADC1 and the other eight profiles do not receive that warning. Hovering any ESP GPIO shows its digital direction capability, input-only status when applicable, mapped ADC unit and channel or `No ADC channel`, the C3 ADC2 restriction where relevant and standalone analog availability.
For sketch input use [F5 with live ADC](#live-adc-and-buzzer).

For an ESP example choose any of the nine ESP profiles, then
**Tools → ESP32 potentiometer divider** or **Tools → ESP32 photoresistor
divider**. The generator follows the selected ESP board, uses 3V3 and GND,
and wires ADC1 channel 0 (GPIO36 on classic ESP32, GPIO1 on S2/S3, GPIO0
on C3/C6). Open **Analog** on the circuit toolbar. The potentiometer
starts at 1.65 V, showing `ADC1 ch0 · ideal 12-bit 2048 / 4095`; 0% and
100% wiper saturate at 0 and 4095. The photoresistor example uses R1 from
3V3 to the GPIO and LDR1 from the GPIO to GND, so its 50% light midpoint
is 1.65 V and brighter light lowers the GPIO voltage. ESP GPIOs keep
their Hi-Z, LOW, HIGH, Pull-up and Pulse drive controls in Analog; ADC
capability does not make them analog-only. The bundled sketches use `analogRead()` in F5.

### Live ESP analog inputs

Install the [updated QEMU panel](../M4.md#esp-wiring-and-gpio) and open either
ESP divider. Press **F5** and move the wiper or light slider. The inspector
shows the most recently queued voltage and estimated code. Stop the run
to see captured UART0 output. Firmware can read a different sample.

For custom circuits click the wired GPIO, then **Use ADC** in the canvas
toolbar. Select the pin again and choose **Use digital** to switch back.
Digital is the default. Keep ADC networks separate from digital signals
except for shared supply rails. Up to 16 ADC inputs share the solver bounds
below. C3 GPIO5 remains available for standalone analysis only as an ADC.
Older projects carrying `.siflux-standalone-analog` remain standalone.
Open a new divider from Tools to try the live version.

The [live model](../M4.md#live-esp-adc) supports default one-shot raw reads
over an ideal 0–3.3 V span. The S2 firmware defaults to 13 bits (0–8191).
The other profiles default to 12 bits (0–4095). Standalone Analog always
displays a 12-bit ESP estimate. Calibration, `analogReadMilliVolts()`,
attenuation changes, continuous conversions and electrical loading are
outside the model. Sketches are not scanned for unsupported calls.

### Model assumptions

- **Sources and probes.** Battery voltage uses the selected millivolts.
  Batteries and Uno supply pins are ideal sources. Wired Ground symbols
  share Uno GND. An isolated circuit without Uno connections uses the
  first battery negative by ID as its reference. Connect every component
  terminal. A floating net or incompatible ideal sources can prevent a
  solution. Current is positive from the first terminal to the second,
  including + to − for a battery and A to K for a diode.
- **Stimuli.** Wired signals start at high impedance. Analog-only A6/A7 have no drive controls; ESP GPIOs, including ADC-capable and input-only pins, keep their drive controls. HIGH and LOW
  drive the modeled logic supply and 0 V through 25 Ω. Pull-up uses 30 kΩ. Pulse drives HIGH
  over the middle half of a transient and LOW otherwise. Switches and
  buttons are open or closed with 10 mΩ contact resistance.
- **Resistive sensors.** Wiper position divides the specified resistance
  between 1–W and W–2 with a 1 mΩ minimum per leg. Light varies the
  photoresistor logarithmically from 100 times its nominal resistance
  through nominal at the midpoint to 0.01 times nominal. This control
  is relative and has no lux calibration.
- **Energy storage.** DC opens capacitors and uses 10 mΩ coil resistance.
  Transients start with zero capacitor voltage and zero coil current.
  The first sample is one step after startup. The solver uses fixed-step
  backward Euler integration. Increase the step count or shorten the
  window to check resolution. Sharp edges and oscillations can be missed
  or damped.
- **Diodes and indicators.** A piecewise linear diode uses a 0.7 V knee.
  LED knees are 1.8 V red, 2 V amber, 2.2 V green and 3 V blue or white.
  Each uses 10 Ω above the knee and 10 GΩ below. Symbols highlight above
  1 µA forward current. The buzzer is a 250 Ω load with a visual indicator
  at 2 V forward bias. It sounds while the selected sample meets that
  threshold in the open Analog view. Sound pressure and LED brightness
  are unmodeled. See [circuit volume](#optional-linux-sound).
- **Fuses.** A 10 mΩ fuse opens immediately above its rated absolute
  current. The solver repeats that step with the fuse open. The trip time
  appears in the results and the fuse stays open until a new analysis.
  There is no thermal delay, damage model or safety qualification.

The combined limit is 96 nets and ideal voltage sources, 32 diode
iterations per solve, 2,048 samples and a three-second solve budget.
The window spans 1 ns to 60 s. Failed runs return a diagnostic without
partial traces. Offline numerical tests check divider voltage, RC and RL
at one time constant with 128 and 256 steps, source and diode polarity,
sensor controls, pulse timing, fuses, invalid requests and floating nets.
Run `cargo test --all-features --locked --offline design::analog` in the
repository root. See the [independent ngspice checks](../M4.md#independent-spice-checks).

## Live ADC and buzzer

For older installations, choose
**Tools → Simulator setup → Update simulator**. The old worker
remains available to earlier app versions. No restart or change to
`M1A_HOME` is required after the update in this version. The terminal
equivalents from a trusted checkout are `python3 tools/provision.py
--desktop-update` and, for new installations, `python3 tools/provision.py
--desktop-install`. Both may download missing pinned inputs.

1. Select an AVR board and open **Tools → Analog example**. The example follows
   the selected AVR profile and uses Serial1 on Leonardo and Micro. With an
   ESP profile selected **Tools → Analog example** still opens on Uno; use the
   separate **Tools → ESP32 potentiometer divider** or **Tools → ESP32
   photoresistor divider** entries for standalone ESP Analog. Review the [sketch](../fixtures/analog.ino)
   and [wiring](../fixtures/analog.json). Click the speaker next to **Output**
   to mute before running if desired. Press **F5** and approve only a
   trusted snapshot.
2. Hover over **Potentiometer** in **Pin inspector**. The blue outline
   identifies RV1 on the schematic. Click its name to center it without changing zoom.
   Drag the symbol horizontally, move the slider, or enter a percentage
   in **Wiper**. The arrow moves from terminal 1 toward terminal 2.
3. Open **Tools → Serial monitor**. After C1 settles, the midpoint reads
   511. At 100% the sketch reads 1023 and drives D7 HIGH, activating BZ1.
   At 0% it reads 0 and drives D7 LOW. Expand D7 to see the buzzer state
   independently of the sketch's serial text.

The [pin inspector](#pin-inspector) opens when live samples arrive.
Click the active inspector icon to hide it. Click it again or use **Pins** on the live toolbar to restore it.
Click a component label to inspect without operating it. Click the switch
symbol to toggle, hold a pushbutton, or Shift-click to latch or release.
**Pause** holds the last samples while controls show requested settings.
**Reset view** fits the circuit. Stopping restores the editor camera and
previous sidebar. The inspector keeps values readable on crowded schematics.

For a second example, choose **Tools → Mega light divider**. Adjust **Light**
during F5 and compare the voltage on A15 with the sketch output. LDR1 and
R1 are equal at 50% light, giving 2.5 V. Brighter light raises the voltage.

The [ADC solver](../src/design/analog/adc.rs) accepts up to 24 nets and
12 live controls across wired analog inputs on AVR and ESP.
Wiper and relative light settings
have 0.1% resolution (0–1000 internally). The inspector names directly
connected ADC pins and uses **ADC network** for indirect connections.
Percentages describe the requested settings. Digital rows
show qualitative GPIO levels. The live panel shows the last queued solver voltage and estimated code for each wired input (10-bit on AVR). The sketch may sample a different instant. Each F5
run starts at the midpoint with contacts open and zero stored energy.
Analog networks can share 5V, 3V3 and GND with the digital circuit.
Digital output feedback into the analog network is unsupported. Use
high-impedance inputs and DEFAULT reference. In an ADC run, disconnected
channel reads, output mode, internal pull-ups, unstable or floating nets,
voltages outside 0 V to AVCC and other references stop the run.

The [worker](../tools/interactive.c) consumes 100 samples per 10 ms
of simulated time. Each row holds 16 millivolt values for 1,600 cycles at 16 MHz or 800 cycles at 8 MHz. A ready byte prevents partial block reads. Each slice
ends on an instruction boundary. The fixed 100 µs resolution can miss
faster signals. Changes apply to the next block produced. Host polling,
buffering and pauses affect latency. The solver preserves capacitor,
coil and fuse state between blocks. Simavr 1.7 truncates millivolts
times 1023 divided by AVCC in millivolts. On Uno, 2.5 V gives 511 while the standalone
ideal conversion gives 512. Controls are absent from replay evidence.
The sampled digital panel provides no ADC timing or electrical verdict.

### Optional Linux sound

Click the speaker in the bottom bar to mute or restore the last nonzero
volume. The arrow opens **Circuit volume**. The setting starts at 25% and
applies to all projects for this app session, in both live and standalone
Analog views. An active buzzer produces a continuous 1 kHz tone. Multiple
active buzzers share one tone at the same level. Pausing or stopping
silences the live circuit. Muting leaves the simulated outputs unchanged.
The indicator follows sampled activity, so brief pulses can be missed.
The tone does not reproduce firmware PWM frequency.

The [tone helper](src/canvas/buzzer.rs) uses the system
`/usr/bin/aplay` from [ALSA utils](https://www.alsa-project.org/),
tested with version 1.2.16 against the null PCM. Audible output requires
ALSA lib and the PipeWire ALSA plugin. The worker streams 10 ms blocks of
mono S16_LE at 8 kHz with 5 ms gain ramps. It exits after 200 ms of
silence or two seconds of stalled writes. Audio buffering adds latency.
It takes no filenames or project options and performs no recording or
device enumeration. If the speaker turns amber, open the arrow for the
error and **Retry audio**. Simulation continues without sound.
These user-provided Linux packages stay outside the binary. ALSA utils
is GPL-2.0-or-later. Review source, license, notices and redistribution
requirements before packaging any tools. See [M4 verification](../M4.md#live-analog-verification).

## Digital component models

For ESP circuits, see [ESP wiring and GPIO](../M4.md#esp-wiring-and-gpio)
and [ESP standalone analog inputs](../M4.md#esp-standalone-analog-inputs).
Install the separate QEMU panel worker for all nine profiles. Use GPIO numbers
and 3V3. Live UART0 output streams during simulation, and bidirectional UART0 RX/TX works on `esp32`, `esp32cam`, `nodemcu-32s`, `esp32doit-devkit-v1`, `lolin32`, `esp32s3`, `esp32c3`, and `esp32c6` (FIFO-full RX; call `Serial.setRxFIFOFull(1)` for single-byte reads). `esp32s2` streams live UART0 TX only. Expanded pin rows and
hover details show the ADC unit and channel for mapped ESP GPIOs. For firmware reads see [Live ESP analog inputs](#live-esp-analog-inputs).

For [digital inputs](../M4.md#digital-input-modes), wire a switch or button
to GND with `INPUT_PULLUP` (active-low), or to the logic supply with
`INPUT_PULLDOWN` on ESP (active-high). With `INPUT`, add a resistor to the
opposite rail: a pull-up to the supply for active-low wiring or a pull-down
to GND for active-high wiring. AVR has no internal pull-down, so active-high
wiring always needs an external pull-down and `INPUT`. Classic ESP32
GPIO34–39 and S2 GPIO46 are input-only. Classic GPIO34–39 require external
pulls in either direction. The simulator accepts internal pulls on S2 GPIO46. The editor shows the expected
mode for each pin, and expanded pin rows explain internal or external pulls,
active-high/low polarity and input-only pins.

Bundled **Tools** GPIO examples open prewired circuits and matching sketches:
**GPIO LED example** (Uno output), **GPIO pull-up example** (Uno active-low),
**GPIO pull-down example** (Mega active-high external pull-down),
**ESP32 pull-down example** (ESP32 active-high internal pull-down),
**GPIO switch example** (Leonardo) and **GPIO two buttons example** (Uno
with two inputs and two LEDs). They validate offline without a firmware build.

For AVR F5, give each channel a distinct digital pin. Use D0–D19 on
ATmega328P and ATmega168, D0–D69 on Mega or D0–D23 on Leonardo and
Micro. Use **Tools → Simulator setup → Update simulator** on older
installations. **Project → Sample pins and UART** captures the full
digital range. See [AVR wiring and GPIO](../M4.md#avr-wiring-and-gpio)
for pin aliases, UART conflicts and test coverage. [Live ADC](../M4.md#avr-analog-inputs) supports all 19 AVR profiles. The 3.3 V Pro and Fio profiles use 3V3 and 3300 mV in
place of 5V and 5000 mV in the table below.
A design with only ADC inputs also works. A wired Ground symbol anywhere in the
drawing shares board GND, including in existing version 2 files. Check older
drawings for newly joined returns. Unwired pins and unsupported branches
still leave the design editable with a diagnostic.

| Part | Wiring and digital behavior |
|---|---|
| Potentiometer | Connect 1 and 2 across 5V and GND in either order. Connect W to a digital INPUT. Click to switch between HIGH and LOW. |
| Photoresistor | Connect between a digital pin and GND. Use INPUT_PULLUP or a resistor to 5V with INPUT. Click to switch between dark (HIGH) and light (LOW). |
| Battery | A separate 5000 mV source can supply a pull-up or potentiometer. Connect − to GND and keep + separate from Uno supply pins. |
| Capacitor | Connect a supply or an existing digital channel to GND through the capacitor. It is open at steady state. |
| Inductor and fuse | Series links conduct continuously. The fuse stays intact. |
| Diode | Like the LED, connect A through a resistor to a digital output and K to GND. The fill indicates a driven HIGH. |
| Buzzer | Connect + to a digital output, optionally through a resistor, and − to GND. A driven HIGH highlights the symbol and sounds the buzzer unless muted. |

These are qualitative GPIO models. They do not calculate analog readings,
light levels, voltage drops, current, transients or component ratings.
For a quick editor check, connect a buzzer to D4 and a Ground symbol.
Look for D4 under **Digital outputs** in **Pin inspector**. Move the return to 5V to see the wiring
diagnostic. No build or hardware is needed.

## Assistant panel

Choose the backend from the menu on the panel title. Switching starts a new
chat. Every backend gets the same prompt, scope, secret filter and limits,
and must return one reply matching [`reply.json`](src/reply.json). SiFlux
validates it and applies nothing until it passes the shared review. No
client binary is bundled, and SiFlux never handles client sign-in. The menu
shows each backend's icon with its status in words. Backends that are not
installed are dimmed.

| Backend | Connection | Setup |
| --- | --- | --- |
| Codex (default) | `/usr/lib/openai-codex/bin/codex` | [Codex](#codex) |
| Claude Code | `/usr/lib/claude-code/claude`, your own sign-in | [Command-line agents](#command-line-agents) |
| Antigravity | `/usr/bin/agy`, your own Google sign-in | [Command-line agents](#command-line-agents) |
| OpenCode | `/usr/lib/opencode/opencode` | [Command-line agents](#command-line-agents) |
| Ollama, LM Studio | `127.0.0.1` | [Local model servers](#local-model-servers) |
| Anthropic, OpenAI, Gemini, OpenRouter | HTTPS with your API key | [API key services](#api-key-services) |
| External MCP clients | Private Unix socket, opt-in | [MCP bridge](#mcp-bridge) |

- **Agent** sends the board, all current files including unsaved text and
  read-only project instructions, wiring if present and completed chat turns
  to the selected backend. The prompt lists standard pins once per part
  type and keeps separate pin lists for the board and legacy names. Hover over
  the scope line to see filenames and the destination.
  Inspect files before sending. The local filter catches only some secrets
  and host paths. **Chat only** excludes project data and disallows changes
  and runs. Switching modes or backends, changing projects or **New chat**
  starts a new conversation and turns Turbo off. Earlier ones stay in
  [chat history](#chat-history).
- Enter or **Send** submits a message. Shift+Enter adds a line. Try
  “Make the built-in LED blink at 2 Hz.” **Stop** cancels the active request.
  Firmware edits apply to existing tabs in memory. Expand **Changes** to
  inspect them without jumping to the bottom of the chat. Green `+` lines
  show additions and red `-` lines show removals. Firmware replacements
  show the complete old and new file. **Undo changes** restores the previous snapshot while
  the project still matches. Save explicitly. Wiring proposals open the
  [circuit comparison](#review-wiring), including any accompanying source edits.
- **Suggested commands.** Assistants cannot run anything. When a request
  needs your own terminal, such as serial port permissions, drivers or
  system packages, the reply lists up to eight commands, each with its
  purpose and a **Copy** button that copies it exactly as shown. SiFlux
  never runs, pastes or schedules them, in Chat only, Agent or Turbo. The
  shared engine rejects the whole reply if a command or purpose is empty,
  too long (500 and 300 bytes), spans several lines or contains control,
  bidirectional or zero-width characters. Commands that use administrator
  rights, delete files, run downloaded or generated scripts, write to disks
  or devices, change permissions, install software, change services,
  drivers or users, or chain several commands carry a plain warning. The
  warnings help you read a command; they are not a safety check. MCP
  clients cannot send commands through the bridge.
- **Turbo** skips wiring review. For an approved run with a recognized
  compiler error it sends one repair request with the same project, chat
  and first recognized filename and line number. Compiler logs stay local.
  Each build or simulation requires explicit trust in the displayed snapshot,
  tools and dependencies. Review all generated code. There is no sandbox
  for untrusted builds. Agents cannot delete files, install libraries,
  invoke a shell or access physical boards.
- During a request the panel shows the submitted scope, elapsed seconds
  and the latest stage. Longer requests ask for short updates; the panel
  shows up to three recent messages explicitly marked as commentary, which
  only Codex currently sends. Updates disappear when the request ends and
  stay out of chat history. Reasoning text and raw events are hidden.
- One chat request at a time, 1 MiB prompt and 256 KiB reply. Chats have
  no length limit: when the history no longer fits the prompt, the oldest
  exchanges are left out and the prompt says how many. Each backend section
  lists its own time and stream limits.

### Chat history

The clock button beside **New chat** lists the chats of the open project.
Click one to reopen it. Point at a row to pin or delete it.

- Chats are saved when you send a message and when a reply arrives. SiFlux
  keeps the 128 most recently used chats of each project. **Pinned** chats
  stay on top, do not count towards the 128 and are never removed
  automatically.
- A saved chat holds the messages, the suggested commands and whether a
  reply changed the project. Diffs, project files and API keys are not
  stored. Turbo, build approvals and pending wiring do not come back.
- A reopened chat keeps its **Agent** or **Chat only** mode and continues
  with the backend you have selected, which then receives the earlier
  messages. SiFlux says so when the chat started with another backend. The
  next request uses the current project, not the one from back then.
- Nothing is added to project folders. Chats are plain text in
  `.siflux-chats/<project>/` in the sketchbook, one `.jsonl` file each,
  readable only by your account (folders 0700, files 0600). Avoid pasting
  secrets. There is no encryption or sync.
- Chats of a project you have not saved yet are kept together and move
  along when you first save it. **Save as** gives the copy the open chat
  and leaves the rest with the original.
- Folders are matched by project name. If you rename a project folder
  outside SiFlux, rename its `.siflux-chats` folder too.
- A damaged file, or one from a newer version, is counted in the list and
  left alone.
- Turn saving off with **Preferences → Save chats on this computer**.
  Existing chats stay until you delete them. **Delete all** covers the open
  project, including pinned chats.

### Verification status

Checked on Linux x86-64 on 2026-12-21. “Scripted” means recorded or
synthetic responses in offline tests; no live reply means no real model
has answered a SiFlux prompt through that path.

| Backend | Offline tests | Live checks | Open |
| --- | --- | --- | --- |
| Codex | Scripted turns, restricted startup, Landlock path lists | ChatGPT sign-in: validated Blink project edit under file confinement | Live quotas; larger projects |
| Claude Code | Scripted events, sign-in gate | Restricted startup, sign-in status, full flag set stopping at a missing sign-in, Claude Pro: validated Blink project edit | API-billed reply; larger projects |
| OpenCode | Scripted events, free-tier error, read-only agent rules, file copy, Landlock confinement | Restricted startup, model list, unknown-model run, free `opencode/big-pickle`: validated Blink project edit | Connected providers and OpenCode Go; larger projects |
| Antigravity | Scripted protocol turns, copy and comparison, declined permissions | Model list, Google sign-in: validated Blink project edit, follow-up in the same conversation and a wiring change (2026-12-22) | Larger projects; other models |
| Ollama, LM Studio | Scripted HTTP streams | Ollama `qwen3.5:4b` on GPU: validated Blink project edit | LM Studio live reply; larger projects and other models |
| Anthropic, OpenAI, OpenRouter | Scripted HTTP streams | Verified TLS and unauthenticated model lists | Keyed replies |
| Gemini | Scripted HTTP streams | Verified TLS and the missing-key and wrong-key errors; keyed reply confirmed by the user (2026-12-22) | Larger projects and other models |
| MCP bridge | Socket, protocol and review flow | `siflux mcp` over stdio without a window | Claude Desktop or Cursor against a running window |

### Codex

On Linux x86-64 install the official Codex CLI separately using the
`openai-codex` package. Sign in outside SiFlux with `/usr/bin/codex login`.
Check `/usr/bin/codex login status` in a terminal. The panel uses the static
executable at `/usr/lib/openai-codex/bin/codex` and requires Linux Landlock.
Version 0.177.4 is the minimum. Newer version numbers have no upper limit.
The client must still support the restricted execution options and structured
output. A failed request never retries with weaker restrictions.
CLI 0.177.4 can emit an error item before a turn starts. SiFlux skips
that session notice and still requires a completed turn and a final reply.
A signed-in dummy request with gpt-6.1-terra and medium effort passed
on Linux without sending a project.

- The **5h** and **7d** bars beside **Codex** show the percentage left.
  Hover for usage, local reset times and the last update. Click either bar
  to refresh, even during a reply. Repeated clicks share the same request.
  Startup queues a background account check that can contact OpenAI as
  soon as the Codex panel is visible and the window has focus. Under the
  same conditions, the bars refresh after turns, at reported resets and
  every five minutes. A failed read shows **!** and pauses
  scheduled retries until another click or turn. Other backends show no bars.
- Use trusted local Codex settings. A separate official
  [app server](https://developers.openai.com/codex/app-server/) reads
  `account/rateLimits/read` over stdio with a 15-second deadline after
  version detection. SiFlux sends no chat or project content for this read.
  Only the default bucket is shown, using the returned window lengths.
  Credits and model-specific buckets are excluded.
- Choose a model and reasoning level below the composer. The installed
  client lists the models [your account offers](#model-lists). Leave both at
  default to use the client's defaults.
- The JSON event stream is limited to 1 MiB. Requests allow 5 seconds for
  the version and 120 seconds for the reply. Requests use private temporary
  directories, restricted execution and ephemeral sessions. Landlock limits
  Codex to system files and its own `~/.codex`, as described under
  [command-line agents](#command-line-agents). Use a trusted client and host. Provider
  retention policies still apply.

The [CLI review](../M3.md#assistant-panel) covers provenance, licensing and
runtime dependencies. Rechecked the official
[non-interactive interface](https://developers.openai.com/codex/noninteractive/),
[authentication](https://developers.openai.com/codex/auth/) and
[provider policies](../M2.md#provider-policy) on 2026-12-15. Use an eligible
account and follow workspace policies. SiFlux never handles sign-in tokens.

### Model lists

Codex, Claude Code and Antigravity list their own models, so new ones appear without a
SiFlux update.

- SiFlux asks when you select the backend or first open the panel, and again
  with **⟳**. It sends no prompt and no project data. Codex answers
  `model/list` from its app server; Claude Code answers the `initialize`
  request of its stream mode. Either client may contact its provider. SiFlux
  keeps only model names, defaults and thinking levels.
- The menu offers only the thinking levels a model supports. A level the new
  model lacks returns to **Default**.
- If the check fails, a short built-in list stays in use and the **⟳**
  tooltip says why. A selected model that is no longer listed returns to
  **Default**.
- SiFlux keeps Claude Code's telemetry and other nonessential traffic off.
  In that mode it lists only the current Opus, Sonnet, Haiku and Fable.
  SiFlux adds Opus 5.5 and Sonnet 5.5, whose availability it cannot check.

### Local model servers

Choose **Ollama** or **LM Studio** from the menu on the panel title. Both
connect only to this machine:

| Backend | Address | Setup |
| --- | --- | --- |
| Ollama | `127.0.0.1:11434`, native `/api/tags` and `/api/chat` | `ollama serve`, then `ollama pull <model>` |
| LM Studio | `127.0.0.1:1234`, OpenAI-compatible `/v1/models` and `/v1/chat/completions` | Download a model and start the local server in the Developer tab without authentication |

- The model list is read when you select the backend or first open the
  panel, and again with **⟳**. There is no background polling. A stopped server
  shows how to start it. The remembered model is selected again when it is
  still installed.
- Ollama models marked remote or `cloud` and embedding models are hidden.
  The server's own settings still decide where a model runs. Treat a
  local server like any other provider.
- Requests use the same prompt, scope, secret filter, limits and review as
  every backend. The reply schema is enforced through Ollama `format` and LM Studio
  `response_format`. Small models often fail it, and SiFlux then rejects the
  reply. Reasoning text is never shown or kept.
- Ollama receives a context window sized to the prompt, from 8K to 128K
  tokens, and `think: false` so reasoning models such as Qwen 3.5 answer
  directly instead of spending the reply budget on reasoning. LM Studio uses
  the context length chosen when the model was loaded.
- Requests stop after 5 minutes without data or 15 minutes in total. The
  stream is limited to 16 MiB and the reply to 256 KiB. **Stop** cancels
  within a quarter second.
- Ports are fixed defaults. Another local user could listen on them first.
  Use a trusted host.

Run `cargo test --locked --offline live_ollama -- --ignored` with Ollama
running. `live_ollama_returns_a_schema_reply` sends one small prompt without
project data; `live_ollama_answers_a_project_prompt` sends the sample Blink
project with “Make the LED blink twice as fast.” and checks the reply with
the panel's validation. `SIFLUX_OLLAMA_MODEL` selects the model.

### API key services

Choose **Anthropic**, **OpenAI**, **Gemini** or **OpenRouter** from the same menu,
then click **API key** in the panel header. Create keys only on the provider's own
console. SiFlux sends the key to that provider's fixed HTTPS address and
nowhere else:

| Service | Endpoint | Models listed |
| --- | --- | --- |
| Anthropic | `api.anthropic.com`, `/v1/messages`, `anthropic-version: 2026-10-21` | Models reporting structured-output support |
| OpenAI | `api.openai.com`, `/v1/chat/completions` | `gpt-`, `chatgpt-` and `o<digit>` chat models; audio, image, realtime, search, Codex, `-pro` and other non-chat names are hidden |
| Gemini | `generativelanguage.googleapis.com`, `/v1/interactions` | `gemini-` text models; image, speech, live, robotics and similar names are hidden |
| OpenRouter | `openrouter.ai`, `/api/v1/chat/completions` | Models with `structured_outputs`; routing requires providers that honour every parameter |

- Keys stay in memory for the session unless **Remember on this computer** is
  ticked. Remembered keys are written unencrypted to `.rust-api-keys.json`
  in the private sketchbook with mode 0600, never to preferences, exports
  or chat. **Remove key** deletes it from both. A key is 8–512 printable
  ASCII characters. Request buffers and the key field are wiped after use.
- The model list is read only after a key exists, when the service is
  selected or first shown, and on **⟳**. Anthropic offers effort levels;
  Default sends none. Opus 5.6 is preselected when nothing is remembered;
  it needs an API organization with 30-day data retention. Anthropic Fable
  5.1 and 5.2, Opus 5, 5.5 and 5.6 and Sonnet 5.5 and 5.6 opt into
  server-side refusal fallbacks, so a declined request may be answered by a
  fallback model, billed as that model. Other refusals and filters show as declined replies.
- Gemini uses Google's stable
  [Interactions API](https://aistudio.google.com/docs/interactions-overview)
  with `store: false`, so Google does not keep requests for later turns. Create
  keys in Google AI Studio. Gemini Helium is preselected because it has a free
  tier; Carbon and Neon need billing. Thinking levels follow Google's
  [documented list](https://aistudio.google.com/docs/thinking) because its
  model list does not report them. Unknown models offer Low to High, and 2.x
  models Default only.
- Without billing, Google may use Gemini prompts and replies to improve its
  products and people may review them; the key dialog says so. Google's
  [API terms](https://aistudio.google.com/docs/terms) require users to be 18 or
  older, limit use to professional or business purposes, and require the paid
  tier for apps offered in the EEA, Switzerland or the UK. Review them before
  any release. This key is unrelated to an Antigravity or Google AI
  subscription, which SiFlux does not use.
- Replies use JSON-schema structured output, the same prompt, scope, secret
  filter and review as every other backend. No sampling settings are sent.
- TLS uses [rustls](https://github.com/rustls/rustls) with the ring backend
  and the system certificate store through
  [rustls-native-certs](https://github.com/rustls/rustls-native-certs). The
  ring backend lacks post-quantum key exchange; aws-lc-rs would need a C and
  CMake build. Proxies and custom endpoints are unsupported.
- Requests stop after 2 minutes without data or 10 minutes in total, with the
  same stream and reply limits as local servers. Error messages name the
  provider status, such as an invalid key, missing credit or rate limits,
  and hide anything resembling a secret.
- Provider billing, retention and terms apply. Using a key sends the selected
  project context off this machine; **Chat only** sends none.

Run `cargo test --locked --offline live_tls -- --ignored` to request each
model list once without a key, and Gemini also with a made-up one. It checks
certificate validation and error mapping and sends no project data. No keyed request has been made by the
test suite.

### Command-line agents

**Codex**, **Claude Code**, **Antigravity** and **OpenCode** appear in the same menu. Opening
the menu checks one fixed distribution package path per client; nothing is
searched on `PATH` and nothing is polled. A client is offered only when the
file, and every directory above it, is root-owned and not writable by group
or others. Missing clients are greyed out and name the expected path:

| Client | Package binary | Minimum |
| --- | --- | --- |
| Codex | `/usr/lib/openai-codex/bin/codex` | 0.177.4 |
| Claude Code | `/usr/lib/claude-code/claude` | 2.1.353 |
| Antigravity | `/usr/bin/agy` | 1.6.1 |
| OpenCode | `/usr/lib/opencode/opencode` | 2.6.4 |

Each request runs the binary directly, not a wrapper script, in a fresh
private temporary directory with a cleared environment and its own process
group. Linux Landlock (ABI 3, Linux 6.2 or newer) allows executing only
that binary and its root-owned ELF loader, so client tools, language
servers, updaters and helper downloads cannot start programs. The same
ruleset confines files for every client, Codex included:

| Access | Paths |
| --- | --- |
| Read | `/usr`, `/etc`, the target of `/etc/resolv.conf`, `/proc`, `/dev/urandom`, `/dev/random` |
| Read and write | The private directory, its `tmp` (passed as `TMPDIR`), `/dev/null` |
| Codex | `~/.codex` |
| Claude Code | `~/.claude`, `~/.claude.json` and an absolute `CLAUDE_CONFIG_DIR` |
| Antigravity | `~/.gemini` |
| OpenCode | Read `~/.config/opencode`; write its data, cache and state directories |

Everything else in your home directory, other projects, `/run`, `/tmp`,
`/var`, devices and `/sys` is denied. Within `/proc` the kernel still hides
other processes' environment, memory and open files from a
Landlock-restricted process. Network access is not restricted. Sign in with
each client in a terminal; SiFlux never reads or handles its credentials.

- **Claude Code** runs `-p` with `--tools ""`, `--strict-mcp-config`,
  `--restricted`, `--safe-mode`, `--disable-slash-commands`,
  `--no-session-persistence`, `--permission-mode dontAsk`,
  `--permission-prompts none`, four turns at most, a short system prompt and
  `--json-schema` with `reply.json`. Only the final result's
  `structured_output` supplies the reply. Models come from the client's own
  [list](#model-lists); effort is passed as `--effort`.
  Nonessential traffic is disabled.
- Before each Claude Code request SiFlux reads `claude auth status --json`
  and continues for the user's own sign-in: a Claude plan (`claude.ai`) or
  API billing (`api_key`). Anthropic's
  [legal and compliance terms](https://code.claude.com/docs/en/legal-and-compliance),
  checked on 2026-12-21, allow "an end user … signing in to the unmodified
  Claude Code binary with their own Claude subscription", while developers
  may not offer Claude login in their own apps, "collect, store, or
  intermediate" its credentials, or route requests through plan credentials
  on behalf of their users. SiFlux therefore only launches your installed,
  unmodified binary. Sign in with `claude auth login` in a terminal; SiFlux
  never sees the sign-in, never offers one and never shares an account
  between users. Plan usage counts against your own limits, which Anthropic
  sizes for ordinary individual use. Environment tokens (`oauth_token`) are
  refused because SiFlux does not forward them. `ANTHROPIC_API_KEY` and an
  absolute `CLAUDE_CONFIG_DIR` are the only variables passed through.
- **Antigravity** runs `agy acp`, the
  [Agent Client Protocol server](https://antigravity.google/docs/ide/extensions/acp/)
  Google documents for other editors, with no extra flags. SiFlux is the
  client and `agy` owns the sign-in, conversation and agent loop. It edits a
  private copy of the shared files with its own tools; SiFlux compares the
  copy afterwards and passes the difference to the usual review. Wiring
  changes, suggested commands and build or simulation requests come back in
  `siflux-changes.json`. New files and changes to `AGENTS.md` are not applied
  and are named in the reply. SiFlux selects `agy`'s accept-edits mode for
  the copy and declines every other permission request.
- Later messages resume the same Antigravity conversation, so history is sent
  only after a restart, a stopped or failed turn or when reopening a saved
  chat. Antigravity keeps its conversations under `~/.gemini`. Your own
  Antigravity settings apply. Sign in with `agy login` in a terminal; SiFlux
  checks only whether `agy login --status` succeeds, never reads tokens and
  never calls Google itself. Models come from `agy models`.
- Google's [terms](https://antigravity.google/terms), section 6, checked on
  2026-12-22, permit "running the unmodified Antigravity harness through its
  supported interfaces", including "wrapping it with a third-party user
  interface (e.g., via agent client protocol)". They prohibit using its
  sign-in tokens elsewhere, sharing accounts and using it as "a raw model
  proxy for an external agent loop". Some users of other ACP clients have
  reported suspensions of Antigravity access that Google has not explained.
- **OpenCode** runs `run --standalone --format json --archived` with a
  private read-only `siflux` agent, language servers off, and project
  configuration, automatic updates and Claude Code integration disabled. The
  agent may only use OpenCode's `read`, `glob`, `grep` and `list` tools, and
  `external_directory` is denied, so they reach only a private copy of the
  files the prompt already shares. Shell, edits, web access, subagents and
  every other tool are denied; changes still come back only as a proposal
  for review in SiFlux. Its global configuration and provider sign-ins still
  load, including any plugins; review them. Models come from
  `opencode models` when OpenCode is selected or on **⟳**; `claude-code/`
  routes and embedding models are hidden. OpenCode has no schema option, so
  the prompt carries `reply.json` and SiFlux validates the text reply.
  OpenCode keeps each session, archived, in its own database. The provider
  behind the chosen model receives the prompt under its own terms. Do not
  connect OpenCode to a Claude subscription.
- OpenCode's free models work through this agent. OpenCode's
  [Zen documentation](https://opencode.ai/docs/zen/), checked on
  2026-12-21, says "Free-tier chat models require OpenCode"; SiFlux runs the
  user's own unmodified OpenCode with its own agent loop, user agent and
  sign-in, and never calls OpenCode's service itself. An agent without any
  tool was refused with `Free usage limit reached` on 2026-12-21, which is
  why the read-only tools remain. SiFlux never retries a free-tier refusal.
  OpenCode's [terms](https://opencode.ai/legal/terms-of-service) limit use
  to your own account and purposes. During a free period OpenCode says
  collected data may be used to improve the model, so prefer a connected
  provider or OpenCode Go for private projects.
- Each stops after 10 minutes, with a 4 MiB event stream (Antigravity 32 MiB)
  and a 256 KiB reply. Client diagnostics are never shown; short client errors are shown
  only when they contain no paths or secrets.

`clients_get_only_system_files_and_their_own_state` checks that no client
is granted your home directory or broad system directories, and
`confined_clients_reach_only_listed_paths` checks the Landlock confinement
offline: a confined `/usr/bin/cat` reads its own directory and its own
`/proc/self/maps` but not another directory, `/etc/hostname` or the test
process's `environ`, `maps` and `mem`.

Run `cargo test --locked --offline installed_clients_start -- --ignored`
with both packages installed. It starts each client under the restrictions,
reads the Claude Code sign-in method, runs the full Claude Code request with
an empty account directory so it stops at the missing sign-in, lists
OpenCode models and runs OpenCode with an unknown model. No prompt reaches a
model.

Further opt-in tests use the signed-in account.
`live_opencode_returns_a_schema_reply` (model from `SIFLUX_OPENCODE_MODEL`,
default `opencode/big-pickle`) and `live_claude_code_returns_a_schema_reply`
send one small request without project data;
`live_codex_answers_a_project_prompt`,
`live_claude_code_answers_a_project_prompt` and
`live_opencode_answers_a_project_prompt` send the sample Blink project and
check the reply with the panel's validation.

### MCP bridge

External MCP clients such as Claude Desktop or Cursor can work with the
project open in SiFlux. The client brings its own model and sign-in; SiFlux
only answers tool calls and shows proposals for review.

1. Open **Edit → Preferences…**, tick **MCP bridge for external clients**
   and click **Apply**. The status line shows where the window listens, and
   the status bar shows **MCP bridge on**.
2. Click **Copy client setup** and add the copied `mcpServers` entry to the
   client's MCP configuration. It runs this SiFlux binary as
   `siflux mcp` over stdio.
3. Start a chat in the client. Its first tool call opens **Allow MCP
   client?** in SiFlux, naming the client as it reports itself. **Allow**
   lets that connection read the open project until it disconnects or
   another project opens. **Deny**, **Cancel** or Escape refuse it until it
   reconnects.

| Tool | Effect |
| --- | --- |
| `get_project` | Board, firmware files, wiring, part library and pin lists, editing rules and a revision |
| `propose_changes` | Full replacements of existing firmware files and wiring deltas in the `reply.json` shape, plus the revision. Opens **Review proposed changes** or the on-canvas wiring review |
| `review_status` | `pending_review`, `accepted`, `rejected` or `closed` for the latest proposal |

- Proposals use the same validation as **Edit → Review edits…**: only
  existing firmware files and wiring may change, action must be `none`, and
  a revision from before any edit is refused. Nothing is applied until you
  accept, Turbo never applies it, and **Edit → Undo reviewed edits** works
  afterwards. A new proposal is refused while another dialog, review, chat
  request or run is active.
- No tool builds, simulates, uploads, opens ports, reads files outside the
  project or runs commands. Builds stay behind the usual approval.
- `siflux mcp` writes only MCP messages to stdout and diagnostics to stderr.
  It holds no project data and forwards each call to the window over a Unix
  socket at `$XDG_RUNTIME_DIR/siflux/bridge.sock`, or under
  `/run/user/<uid>` when the variable is missing, as when Claude Desktop
  starts MCP servers. The directory must be
  yours with mode 0700, the socket has mode 0600 and the window checks the
  connecting process's user with `SO_PEERCRED`. Any program running as you
  can still connect and ask for access, so approve only clients you started.
- At most two clients connect at once. Requests are limited to 2 MiB,
  answers to 4 MiB, and a call waits at most 170 seconds for the window, for
  example for your approval. A broken connection is reported, never
  replayed. Messages sent to clients contain no host paths, and projects
  that look like they contain a credential or local path are not shared.
- The window answers calls only while it is running and drawing; a hidden
  or closed window makes calls time out. The client and its provider
  receive the project data you allow under their own terms.
- Supported MCP versions are 2025-11-25, 2025-06-18 and 2025-03-26 with
  `initialize`, and stateless 2026-07-28 requests. Only tools are offered.

Turning the preference off, disabling AI features or quitting closes the
socket and every connection. Starting a second window with the bridge on
reports that another window already accepts clients.

## Review wiring

With Turbo off, agent wiring edits open a read-only **Changes** view.
Translucent green and blue boxes mark added and changed parts. Added wires
keep their normal color with a slim green outline; removed wires are shown
at 20% opacity with a red outline, and removed parts at 30% opacity.
Counts refer to parts. Use **±** on the rail to toggle the **Changes** panel.
The side panel lists values,
moves, rotations, changed connections and a proposed simulation pin plan
or wiring issue. A rerouted wire with the same endpoints stays neutral.

Drag to pan and scroll to zoom. **Before**, **Changes** and **After** share
the same view. **Fit** frames both versions. **Diff** shows the text proposal
and **Diff + sketch** includes any source changes. **Undo** rejects the
pending proposal. **Accept** applies the whole proposal in memory. Use
**Edit → Undo reviewed edits** to restore the previous snapshot while the
project still matches. A requested build still needs separate approval.

For new potentiometers, capacitors and inductors, the reply must include a
nonempty integer string in ohms, picofarads and nanohenries respectively.
For example, a 100 nF capacitor uses `"value":"100000"`. Missing required
values reject the whole proposal before review. Use **Restore prompt** to
request a corrected proposal. Nothing is retried automatically.

To try this offline, create a new circuit, open **Edit → Review edits**,
paste this reply and click **Preview**.

```json
{"summary":"Add an LED","files":[],"parts":[{"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0}
```

## Scope and checks

M2b, M3 and M4 stay open. `rust-ui/` is the sole desktop frontend and
calls the shared Rust engine in the repository root directly. There is no
Qt frontend, dependency, fallback or development target. The Rust desktop
still differs from the removed prototype in saved chat sessions, a manual
attachment picker, separate current-view context sharing, selected-range
one-edit actions, some multi-file operations, keyboard navigation and
accessibility. Native display and resource qualification also remain open.
All future desktop, circuit, routing, accessibility and performance work
targets Rust only. See the [historical transition comparison](COMPARISON.md)
for provenance only.

```sh
cd rust-ui
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo build --release --locked --offline
```

These tests run without hardware, network access, tool provisioning or a
display. See [M3 checks](../M3.md#checks) for the desktop and shared
engine verification suite.

## Verification record

**Assistant backends · 2026-12-21, Linux x86-64.** The checks above passed
with 247 offline tests and 19 opt-in tests skipped by default. New offline
tests cover provider identifiers and preferences, model detection without
polling, HTTP framing, stop and timeouts, verified TLS before any key is
sent, Ollama, OpenAI-compatible and Anthropic streams, refusals and error
mapping, API key validation, storage and redaction, client trust checks and
ELF loaders, Landlock file confinement, Claude Code and OpenCode event
streams and sign-in gating, OpenCode's read-only agent and file copy, the
bridge socket, the MCP protocol and the approve, propose, accept and reject
flow. Opt-in checks run separately on this host passed:
`live_tls` (unauthenticated model lists from the three API services),
`installed_clients_start` (Claude Code 2.1.353 and OpenCode 2.6.4 under the
restrictions, with no prompt reaching a model) and `restricted_client_help`
(Codex). With a Claude Pro sign-in both Claude Code live tests passed: the
Blink request returned a valid edit halving `HALF_PERIOD_MS` and requested a
build in 8 s. With the read-only, confined agent both OpenCode live tests
passed on the free `opencode/big-pickle`: the Blink request returned a valid
edit halving `HALF_PERIOD_MS` and requested a build in 13 s. Before that
change the deny-all agent was refused by the free tier. With file
confinement extended to every client, `installed_clients_start`,
`restricted_client_help` and the Codex, Claude Code and OpenCode live tests
passed again; Codex first timed out because `/etc/resolv.conf` links into
`/run`, fixed by allowing only that target file. For suggested commands,
`live_claude_code_suggests_commands` and `live_opencode_suggests_commands`
asked in Chat only, without project data, how to fix permission denied on
`/dev/ttyACM0`; both returned validated commands, and `sudo usermod -aG …`
carried the administrator and system-change warnings. The three Blink
project tests passed again with the extended reply schema. Both `live_ollama` tests passed with
`qwen3.5:4b` on an RTX 4050 Laptop GPU: the Blink request returned a valid
edit halving `HALF_PERIOD_MS` in 11 s. Without `think: false` the same
request hit the reply limit after 304 s. See
[verification status](#verification-status) for what remains open.

On Linux x86-64 the frontend checks above passed with 181 offline frontend
tests and six opt-in tests skipped by default. Board picker checks cover
family filters, processor and clock search, scrollbar hover and drag,
keyboard navigation, empty
results, cancellation and retrying an incompatible circuit switch. A private
headless Wayland session at 840 × 550 also exercised toolbar opening and
search for Nano and Pro Mini variants. Separate runs covered the
[Uno timing fixture and private display](../M4.md#pin-capture-and-analysis)
and the [eight-lane benchmark](PERFORMANCE.md#logic-analyzer). Headless inspector checks cover search,
filters, watch persistence, advisory wiring checks, analyzer edge search,
cursor timing, export permissions and gaps, direct-net tracing, invalid
circuits, replay labeling, the fixed kit,
live contacts, pause, stale results and a 180-point inspector beside the 44-point rail.
Sketch picker checks cover filtering, keyboard scrolling, click and
double-click selection, failed reads, unsaved changes and opening copies
from a second private book. Scripted Codex checks cover progress, cancellation, commentary
filtering and incomplete, failed or oversized streams. A headless chat
test checks prompt placement, diff colors and scroll position on expansion. Checks cover signal colors, branches, wire previews, recovery after
typing and undo, rejected NUL input,
shortcut modifiers, stale approvals, pin lists in prompts, the Dev preference round-trip, older preference
files without it, Dev-menu placement after Help at the minimum window size,
restart-path resolution, all visual previews and the close dialog's save,
recovery, cancel and failure paths. A process-spawning
transport test takes an exclusive test lock so forked descriptor inheritance
cannot race sketchbook locks. Scripted wiring review checks cover the
switch and resistor fixture, shared zoom and Fit, mixed source edits, stale
proposals, rejection, acceptance and local review with both sidebars hidden. A temporary fixture loaded the
same switch proposal on private headless Wayland at 1× and 1.5× for a
visual check. No signed-in client, build of proposed code or device
participated. Headless input checks drag and hide all three panels, then restore
them in a fresh UI context. A release build restored a 1326 × 787 window
after a compositor close and relaunch on private headless Wayland.
Python 3 is required for the process group fixture. Scripted replies
and headless UI input covered model and effort selection, keyboard and
button sending, cancellation, stale edits, Turbo, diagnostic filtering and
expired build approval. Version parser fixtures include newer minor and
major versions. The optional restricted launch passed with the local
0.177.4 package using only version and help output. Run it from `rust-ui`
with `cargo test --locked --offline restricted_client_help -- --ignored`.
Scripted checks cover disabling AI during a chat, reopening without Codex,
failed preference writes, cancelled usage reads, automatic startup refresh,
the stdio handshake, malformed responses, overlapping refreshes, focus
changes and typing during a failed refresh.
Signed-in replies, live account limits and actual newer binaries remain unverified.

The tests also cover both recorded verdicts, file bounds, CRLF, Unicode,
permissions, links, recovery, conflicts, rename and undo, invalid wires,
proposal scope, board and contact validation, input-bound approvals and
headless egui pointer and keyboard events. Circuit tests cover all 14
library parts, the 17 RGB routes and six branch points, obstacle
weave and detour routing, lane separation, shared trunks, crossing clearance,
value conversion, group edits,
clipboard, drag cancellation, atomic undo, invalid edits at save time and
simulated contact commands. Native
release checks used a private Wayland compositor and virtual input
for the [populated schematic comparison](COMPARISON.md#populated-circuit-check).
The [Uno capture checks](../M4.md#pin-capture-and-analysis) separately exercised
the compiler and simulator. Live provider, physical display and bench
qualification remain open.

From the repository root, the following reference checks passed with
`CARGO_NET_OFFLINE=true`. The ignored tests requiring real tools were left
disabled. Historical Qt offscreen results from the removed prototype are
provenance only and do not count as Rust coverage.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
cargo test --workspace --all-features --locked --offline
cargo build --release --locked --offline
python3 tests/m2.py
python3 tests/m4.py
python3 tools/desktop.py --verify
python3 tests/setup_linux.py
python3 tests/capture.py
python3 tests/guard.py
python3 tools/check_docs.py
python3 tests/integrity.py
python3 tools/qualify.py --verify evidence/m1b/linux-x86_64
```
