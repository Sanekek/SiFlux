# Desktop guide

On Linux x86-64, SiFlux needs Wayland or X11, a working OpenGL driver,
libxkbcommon and procfs. On Windows and macOS some features are
[not available yet](roadmap.md#systems) and say so when you open them.

Contents: [Sketchbook and settings](#sketchbook-and-settings) · [Panels](#panels) · [Shortcuts](#shortcuts) · [Code helper](#code-helper) · [Wiring](#wiring) · [Code and wiring together](#code-and-wiring-together) · [Board settings](#board-settings) · [Building](#building) · [Debugger](#debugger) · [Circuits](#circuits) · [Libraries](#libraries) · [Serial, uploads and boards](#serial-uploads-and-boards) · [Updates](#updates) · [Limits](#limits)

## Sketchbook and settings

| Variable | Default | Purpose |
| --- | --- | --- |
| `SIFLUX_HOME` | `SiFlux` in your home folder | Private sketchbook, open only to you |
| `SIFLUX_TOOLS` | [Depends on the system](setup.md#avr-tools) | Compiler and simulator tools |

Run one window per sketchbook, on a local filesystem. Hidden files in the
sketchbook hold preferences, the last session, recovery drafts, trust records,
original libraries (`.siflux-libraries`), the library catalog
(`.siflux-catalog`) and chats.

- **Files.** A project shows its text files: `.ino`, `.h`, `.hpp`, `.c`, `.cpp`,
  `.S`, `.md` and others. Saving writes only what changed. Folders, pictures and
  whatever else is in the project stay as they are.
- **Open sketch.** The list starts with what you edited last. An icon shows
  which sketches have a circuit, and the buttons above the list show only those
  or only the others. **Other folder…** opens a copy from another sketchbook.
- **Files panel.** Lines show what each folder holds, and the line of the folder with
  the open file is brighter. Rest the pointer on a row to see its path. A file that
  you click opens in a tab with a slanted name, and the next one takes its place.
  Type in it, double-click it or move it to keep the tab. Drag tabs to sort them, and
  right-click one to close others. Tabs show folders only when two files have the same name. After a click on a file or folder, the keys below work there until
  you click elsewhere. A file that you paste goes into the folder of the row, and a copy
  gets a free name. Right-click a row for the rest, such as **Show in file manager**.
- **Failed saves.** If a file cannot be written, SiFlux puts the others back and
  says why.
- **Other programs.** When you come back to the window, SiFlux takes over files
  that changed on disk. If you changed the same file too, it asks which version
  to keep.
- **Removed files and libraries.** They leave the project at once and the disk when
  you save. **Undo** in the status bar brings them back while the message about it
  is there.
- **Next start.** The last project opens again with its tabs and carets. Edits
  that you had not saved are still there, because a recovery draft is written
  700 ms after the last one. If the draft cannot be opened, for example after
  going back to an older SiFlux, it is kept in the sketchbook folder as
  `Unreadable draft 1.json`.

## Panels

A project opens with its parts or files in the side panel. After that the panel
changes only when you ask for it, with two exceptions. The start of a simulation
opens the pin inspector, and the debugger opens when it starts or stops at a line. Your panel comes back after the run. A run that fails opens the output.

## Shortcuts

These are the standard keys. **Help → Keyboard shortcuts** shows the ones in use. **Change keys…** there
opens `shortcuts.txt` from your SiFlux folder in a text editor, with a line for each command, such as
`Save = Ctrl+Alt+S`. Save the file and return to SiFlux to use it. **Reset** brings the standard keys back.
Keys that belong to typing or the clipboard, such as Enter or Ctrl+C, stay as they are.

| Keys | Action |
| --- | --- |
| Ctrl+N, Ctrl+Alt+N | New sketch, circuit |
| Ctrl+O, Ctrl+S, Ctrl+Shift+S | Open, save, save a copy |
| Ctrl+B, F5 | Build, run live |
| Ctrl+U | Upload review. For an added board without uploads: build and save the program |
| Ctrl+P, Ctrl+Shift+P | Go to a file, find a command. A few letters are enough: `mdr` finds `motor_driver.cpp` |
| Alt+1, Alt+2, Alt+3 (Cmd on macOS) | Show code, wiring, both |
| Ctrl+Tab, Ctrl+W | Switch tab, close tab |
| Ctrl+Shift+E, Ctrl+Shift+I | Files, Libraries |
| A | Search the parts to add one |
| R, Delete, Ctrl+C/X/V | Rotate, remove, copy, cut, paste parts |
| F2, Delete, Ctrl+C/X/V in the Files panel | Rename, remove, copy, cut, paste a file |
| Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Undo and redo changes to the wiring |
| F5, F6 | Resume or pause a live run |
| F9 | Set or remove a breakpoint |
| F10, F11, Shift+F11 | Step over, into, out. Before a run, F10 and F11 start it and stop in `setup()` |
| Esc | Clear inspection, then end the run |

In the code, macOS uses Cmd for Ctrl and Option to move by words.

| Keys | Action |
| --- | --- |
| Ctrl+F, Ctrl+H (Cmd+Alt+F on macOS) | Find or replace in every file of the sketch, starting with the selected text |
| Enter, Shift+Enter; F3, Shift+F3 | Next and previous match, in the search; in the code |
| Ctrl+G, F8, Shift+F8 | Go to a line (Ctrl+G on macOS too), to the next error, to the one before |
| Alt+Left, Alt+Right (Ctrl+- and Ctrl+Shift+- on macOS) | Back to where you jumped from, forward again |
| Ctrl+Space, Ctrl+Shift+Space | Names that fit, parameters of a call |
| F12 or Ctrl+click, Shift+F12 | Definition, all uses |
| F2, Ctrl+., Shift+Alt+F | Rename, fix a problem, format |
| Tab, Shift+Tab, Ctrl+/ | Indent, outdent, comment |
| Alt+Up, Alt+Down, with Shift | Move lines, copy them |
| Ctrl+Shift+K | Delete lines |
| Ctrl+D, Ctrl+Shift+L | Select the next or every occurrence |
| Alt+click, Ctrl+Alt+Up or Down | Another caret |
| Ctrl+Shift+\ | The other bracket |
| Ctrl+Shift+[ or ], Ctrl+Alt+0, Ctrl+Alt+J | Fold or open a block, all blocks |
| Ctrl+wheel | Text size. Tab width and size are also in Preferences |

## Code helper

An [optional download](setup.md#code-helper) that reads the sketch while you
type. It underlines errors, completes names of your code and libraries, shows
parameters and descriptions, and makes F12, Shift+F12, F2, Ctrl+. and
Shift+Alt+F work. It is clangd in its own process. Turn it off in Preferences.

- It knows Arduino sketches: functions need no prototypes, and each board has its
  own pins and libraries.
- It checks with another compiler than the build, so the two can disagree.
  **Build** decides.
- It reads projects before you trust them, but never runs them. It ignores
  settings that a project brings along, and on Linux it has no network. It does start
  the compiler of the board, to learn where its headers are.
- Its memory comes on top of SiFlux: about 80 MB for an AVR sketch, 350 MB for ESP8266
  and 650 MB for ESP32. It ends after 10 minutes without typing and gives that back.

Without it, colors, brackets, folding, search and names from the sketch and
Arduino still work, and errors appear after a build.

## Wiring

You choose which pins are connected, and SiFlux draws it. Click one pin and then
another to connect them, or to disconnect them again.

- **GND, 5V and 3V3** are symbols instead of wires. To put a pin on one, click the pin
  and then that supply on the board. Where a symbol has no room, a wire leads to the
  next one.
- **Right-click** a symbol or its pin to disconnect only that pin, or the pin of the
  board to disconnect all of them. If you remove a part, the others keep their supply. A
  copy of a part gets the same supplies.
- A short between two supplies shows all its wires.
- **Wires** find their way by themselves: short, with few turns and crossings, and around
  the parts. Pins that belong together share a line, and a dot shows where it splits.
  Without a dot, wires only cross. When you move a part, its wires follow, and others move
  only to make room or if that makes the drawing clearly better.
- **Parts never overlap.** Drop a part where there is no room, and it lands in the nearest
  free place. While you drag, the part already stands there, and a light outline of it
  follows the pointer. A red outline means that nothing is free nearby, and then the part
  stays where it was. Several selected parts move as one. If a part grows, for example
  an LED matrix, the others make room. Older circuits keep their overlaps until you move
  the parts.
- **Tidy up circuit**, in the **Edit** menu and that of an empty place, places all parts again: what belongs together
  stands together, each signal leads away from the board, and the groups follow the order
  of the pins. Where it fits, parts stand level with their pin, so the wire is straight.
  The connections stay as they are, and the board moves at most to the next point of the
  grid. Undo brings back the old places in one step.
- **Colors:** GND is gray, 5V is red and 3V3 is a darker red. Signals are darker than
  the parts. A signal keeps its color behind a resistor or fuse, but two pins of the
  board never share one.
- **Pin names** of a part whose symbol already explains them, such as a resistor, LED or
  button, appear only when you zoom in close. All other parts always show them.
- **Dim parts** have no wire yet. They light up when you point at them, select them or
  start a wire from them.
- **Highlight connections**, the icon with two joined pins at the right, is off at first.
  Turn it on and point at a part, pin or wire: what it is connected to stays bright, also
  behind a resistor or fuse, and all the rest goes dark. A part shows only its own supply
  symbols. Point at a symbol to see all that share it. Works during a run too.

## Code and wiring together

**Alt+3** shows both. The side you clicked last gets the keys. Point at a pin in
the code, such as `LED` or `13`, and the wire and its parts light up. Point at a
part or a wire, and the code that uses its pin lights up. This follows constants,
lists and common calls. Pins that a sketch works out while it runs stay dark.

## Board settings

Click the board in the toolbar to select another one. ESP32 boards come with
different modules, so they also have settings there. Read yours on the metal cover
of the module: **N16R8** means 16 MB of flash and 8 MB of PSRAM.

| Setting | Values | Boards |
| --- | --- | --- |
| PSRAM | Off, On. S3: Off, QSPI (R2), OPI (R8, R16) | ESP32, S2, S3, XIAO S3 |
| Flash size | 4, 8, 16 MB. S3 also 32 MB | ESP32, S2, S3, C3, C6 |
| Flash mode | QIO, DIO. S3 also OPI, with OPI PSRAM | The same, ESP32-CAM and C6 SuperMini |
| App space | Room for the program, a second copy for updates over Wi-Fi, and files | The first five, ESP32-CAM, LOLIN32, SuperMini, XIAO C3 and C6 |
| Serial | USB-UART chip, built-in USB | S2, S3, C3, C6 |

- Changed settings have a yellow outline, and **Reset** brings back the standard.
  SiFlux only offers what goes together.
- They count for builds, uploads and the code helper.
  [The simulator](simulation.md#boards) keeps standard settings.
- ESP32-CAM and Nano ESP32 always have PSRAM. Nano ESP32, NodeMCU-32S, DOIT, ESP8266
  and AVR boards have no settings.
- SuperMini, XIAO and Nano ESP32 always have Serial on their USB.

**More boards…** below the list leads to [boards from Arduino's list or a
link](setup.md#more-boards). They have the settings that their maker gave them.

Every project remembers its board and settings in `siflux.json`. A circuit has a
board of its own, which counts more. Without either, a project opens with the board
that you used last.

## Building

Projects you create in SiFlux build and simulate right away. Opening a project
from elsewhere, changes made by another program outside SiFlux, or adding a
library with suspicious include paths asks for your trust first. **Build once**
or **Run once** approves one request. **Trust and build** or **Trust and run**
lasts: your edits, an [assistant's](assistant.md#builds-and-simulations) edits,
libraries added in SiFlux (unless include-path warnings fire) and switching
boards keep that trust, and assistants can then build and simulate without a
click. Changes from other programs ask again. Only firmware enters the build,
never `AGENTS.md`. External apps can build a new project
[without the question](assistant.md#what-apps-may-do) if you allow that.

On Linux (6.2 or newer, with Landlock) a build can read only the project, its
libraries, the tools and system folders such as `/usr`, and it has no network. It
can still see whether another file exists and how large it is. Before version 9 of
Landlock it could also ask programs that run, such as the desktop's message bus. On
other systems nothing limits what a build reads. The window says which it is.

Undoing an assistant's change asks for trust again if it brings back code that
came from elsewhere and that you had not trusted yet.

**Tools → Run history** keeps 64 attempts and drops the oldest unless you tick
**Keep**.

## Debugger

Works with AVR boards in the simulator, on every system.

- Click beside a line number to set a breakpoint, then run. A hollow dot marks a
  line that the sketch cannot stop at. Breakpoints also work in tabs and in
  libraries, move with your edits and last until you close SiFlux.
- While the sketch is stopped, the **Debugger** section lists variables, the
  functions that led here, output pins and breakpoints. Changed values are amber.
  Hover a variable in the code to see its value, and click a function to see its
  variables.
- **Not available** means that the variable has no value yet or that the compiler
  no longer keeps it.
- A crash, such as endless recursion, also stops there and shows the line.
- Breakpoints and steps use a special, bigger build. Without them, F5 runs exactly
  the program that a board gets.

## Circuits

**Parts** shows the whole library by category. Point at a part to read what it
does. Drag it onto the wiring to place one, or click it and then place one with
every click until **Esc**. **R** turns it. In the code view, the panel says that it
is only for the circuit.

The search knows names, other words such as `ldr` or `endstop`, and values. Press
**A**, type `10k`, `100n` or `green led`, and **Enter** takes the marked result
with that value. Another **Enter** places it. A new part starts with the last
value you used for its kind.

Click two pins to connect them; click again to disconnect. Double-click a value to
edit it. While you type `1123`, a label shows that it is 1.123 kΩ. Below the parts
you can set the value of the selected ones, how a switch, sensor or potentiometer
[starts](simulation.md#start-states) and how far its slider goes.
Right-click a part to duplicate it or remove its wires, an empty place to add a part or
see the whole circuit, and the board for **Add pin…**. Boards show only the pins you use;
optional `board_slots` in the file record them. Middle-drag, hold Space, or
two-finger scroll on a touchpad to pan; scroll, Ctrl+scroll, or pinch to zoom.
See [simulation](simulation.md) for what runs.

What an [assistant](assistant.md#edits) changes is marked in the wiring until you
keep or undo it.

## Libraries

- Add a library from a folder, a `.zip` or the Arduino catalog. Originals are
  shared and never change, keyed by a digest of their contents. Typing in one makes
  a copy in `libraries/<folder>/` for this project only.
- `siflux.lock` records folder, name, version and digest. Libraries in
  `~/Arduino/libraries` are never used, so a project always builds the same way.
- There are no size limits. SiFlux asks once about files over 4 MiB, more than
  64 MiB of text, more than 10,000 files, non-UTF-8 text or unusual includes.
- Refused: precompiled libraries, links, unsafe paths, paths that differ only
  by case, and ZIP64, encrypted or multi-part archives.
- The catalog goes online only for **Download catalog**, **Refresh** or adding
  a library, and only to `downloads.arduino.cc`. The index must carry Arduino's
  signature and every archive must match its size and SHA-256. That proves
  origin, not a code review.

Not yet available: adding a library from a build error, build-time defines,
excluding files, three-way merge on update, opening library examples as
projects.

## Serial, uploads and boards

See [hardware](hardware.md). A simulated board uses the same Serial monitor.
Timestamps in the Serial monitor are estimates from the baud rate.

To send a message, type in the line at the bottom of the Serial monitor or the
Plotter and press Enter. Up and Down bring back earlier messages, also after a
new run. Esc leaves the line. The menu beside it says what follows each message:
`\n`, `\r`, both or nothing. A message holds up to 255 bytes with that ending. The
Serial monitor shows it in blue where it went out, the Plotter as a blue line.

### Plotter

**Plotter**, beside the Serial monitor, draws the numbers that a sketch prints,
from simulated and real boards. Print one line per sample:

```cpp
Serial.print("temp:"); Serial.print(temperature);
Serial.print(",light:"); Serial.println(light);
```

Commas, semicolons, tabs or spaces separate values, and names are optional. A line
with other text is not drawn. It becomes a mark on the time axis; point at it to
read it. `nan` interrupts a curve.

| To | Do this |
| --- | --- |
| Read a moment | Point at it |
| Pause, or go back to live | Space |
| Look back | Drag. Double-click returns to live |
| Zoom | Scroll, or choose the time at the top |
| Measure time, frequency and change | Shift + drag. Esc removes it |
| Set the scale | Drag its numbers. F fits it again |
| Give each value its own scale | **Lanes** or L |
| Hide a curve | Click its name |
| Use the numbers elsewhere | **⋯ → Copy as CSV** |

The blue line of a message you sent stands at the first output after it, so you
can see what it changed.

The scale grows when a value needs it but never shrinks by itself, so a height
keeps its meaning. Simulated AVR boards give each line its exact simulated time.
For USB and ESP32 the time is when the line arrived, usually within 20 ms. The
plot keeps 8 curves, the last 200,000 samples and 10,000 messages.

## Updates

**Tools → Check for Updates…** opens the Updates window (`rust-ui/src/app/dialogs/update.rs`), which checks GitHub Releases off the UI thread via `rust-ui/src/http.rs`. Auto-check on startup is enabled by default (delayed ~2 s, skipped in tests, silent when offline) and can be toggled in **Preferences → Updates**. When an update is available and not skipped, a clickable notice appears beside `Ready` in the bottom status bar. Updates are never installed without a click.

- **Channels.** **Stable** tracks non-prerelease `vX.Y.Z` tags. **Dev** tracks tagged prereleases (`vX.Y.Z-*`), including scheduled versioned dev pre-releases (`vX.Y.Z-dev.<YYYYMMDD>.<run>`) published automatically by `.github/workflows/release.yml` when `master` has new commits and at least 6 hours have elapsed since the previous dev release (pausable via the `PAUSE_DEV_RELEASE=true` repository variable, and keeping the newest 10 dev pre-releases). Manual `workflow_dispatch` runs accept `channel=preview` (artifacts only), `dev` (immediate pre-release), or `stable` (draft release). Switching to **Dev** highlights the selector in `AMBER` as a warning.
- **Build identity.** `rust-ui/build.rs` embeds `SIFLUX_BUILD_VERSION`, `SIFLUX_BUILD_COMMIT` and `SIFLUX_BUILD_CHANNEL` at compile time (set by `release.yml`, with local fallbacks to `CARGO_PKG_VERSION` and `git rev-parse`).
- **Verification and install.** Every in-app install downloads `SHA256SUMS.txt`, verifies the platform asset with `ring` SHA-256 before swapping, and uses `App::restart()` (`$APPIMAGE` preferred in `launch_path()`). Self-updates work for AppImage and user-writable portable builds; system package installs (`/usr/...`, `/nix/store/...`, or read-only directories) show **Open release page** instead of overwriting files.
- **Asset naming contract.** Keep `AssetFlavor::expected_name` in `rust-ui/src/update.rs` aligned with `.github/scripts/package_release.py` and `.github/workflows/release.yml` (`SiFlux-<tag>-x86_64.AppImage`, `siflux-<tag>-linux-x86_64.tar.gz`, `siflux-<tag>-windows-x86_64.zip`, `siflux-<tag>-macos-arm64.zip`, and `SHA256SUMS.txt`).

## Limits

In older circuits where parts overlap or almost touch, wires can still go over them. Hyprland with NVIDIA, standalone X11, IME input and screen readers
are not qualified. The folder chooser needs the desktop portal, PyGObject and
libportal 0.10 or newer; without them, type the path.
