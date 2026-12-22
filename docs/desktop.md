# Desktop guide

On Linux x86-64, SiFlux needs Wayland or X11, a working OpenGL driver,
libxkbcommon and procfs. On Windows and macOS some features are
[not available yet](roadmap.md#systems) and say so when you open them.

## Sketchbook and settings

| Variable | Default | Purpose |
| --- | --- | --- |
| `SIFLUX_HOME` | `SiFlux` in your home folder | Private sketchbook, open only to you |
| `SIFLUX_TOOLS` | [Depends on the system](setup.md#avr-tools) | Compiler and simulator tools |

Run one window per sketchbook, on a local filesystem. Keep backups: saving
replaces the whole project directory. Hidden files in the sketchbook hold
preferences, recovery drafts, trust records, original libraries
(`.siflux-libraries`), the library catalog (`.siflux-catalog`) and chats.

A recovery draft is written 700 ms after the last edit and reopens as an
unsaved copy. If a save is interrupted, inspect `.siflux-stage` and
`.rust-draft*` before changing anything. Windows needs three steps to replace a
folder. If one is interrupted, SiFlux puts the folder back when it next opens.

## Shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+N, Ctrl+Alt+N, Ctrl+Shift+N | New sketch, circuit, RGB example |
| Ctrl+O, Ctrl+S, Ctrl+Shift+S | Open, save, save a copy |
| Ctrl+B, F5, Shift+F5 | Build, run live, run a fixed check |
| Ctrl+U | Upload review |
| Ctrl+F | Find in every file of the sketch, starting with the selected text |
| Enter, Shift+Enter; F3, Shift+F3 | Next and previous match, in the search; in the code |
| Ctrl+G, F8 | Go to line, next diagnostic |
| Alt+1, Alt+2 (Cmd+1, Cmd+2 on macOS) | Show code, show wiring |
| Ctrl+Tab, Ctrl+W | Switch tab, close tab |
| Ctrl+Shift+E, Ctrl+Shift+I | Files, Libraries |
| R, Delete, Ctrl+C/X/V/Z | Rotate, remove, copy, cut, paste, undo parts |
| F5, F6 | Resume or pause a live run |
| F9 | Set or remove a breakpoint |
| F10, F11, Shift+F11 | Step over, into, out. Before a run, F10 and F11 start it and stop in `setup()` |
| Esc | Clear inspection, then end the run |

## Building

Builds and simulations run local tools **without a sandbox**. The trust prompt
shows the exact snapshot. **Build once** or **Run once** approves one request.
**Trust and build** or **Trust and run** remembers this version and board; any
change to files, wiring, libraries or board asks again. Only firmware enters
the build, never `AGENTS.md`.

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

Drag parts from the library or press Enter to place them. Click two pins to
connect them; click again to disconnect. Double-click a value to edit it.
**Properties** below the library also sets how a switch, sensor or potentiometer
[starts](simulation.md#start-states) and how far its slider goes.
Right-click the board for **Add pin…**. Boards show only the pins you use;
optional `board_slots` in the file record them. Middle-drag or hold Space to
pan and scroll to zoom. See [simulation](simulation.md) for what runs.

A wiring proposal opens as **Before**, **Changes** and **After** on the canvas.
Accept or reject it as a whole; **Edit → Undo reviewed edits** restores the
previous version.

## Libraries

- Add a library from a folder, a `.zip` or the Arduino catalog. Originals are
  shared and read-only, keyed by a digest of their contents. Editing one makes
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
Messages hold up to 255 bytes including the line ending. Timestamps are
estimates from the baud rate because captures carry no per-line timing.

## Limits

Crowded circuits can show overlapping wires, and dragging in very large plans
is unmeasured. Hyprland with NVIDIA, standalone X11, IME input and screen readers
are not qualified. The folder chooser needs the desktop portal, PyGObject and
libportal 0.10 or newer; without them, type the path.
