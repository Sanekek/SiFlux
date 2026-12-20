# SiFlux Rust desktop performance · 16 December 2026

The second cleanup made copying and validation faster. Full-frame CPU times moved by about 1% or less. A drag that crosses grid cells now costs about 4.6 µs more per preview update. No application-wide speedup follows from these measurements.

## Editor and circuit operations

Each time is the median of 15 release runs. The change column gives the median of the 15 paired percentage changes, with the middle half of those changes in parentheses. Negative means less time. Taking medians separately can give a slightly different ratio.

| Workload | Before | After | Paired change (25th to 75th percentile) | Faster pairs |
|---|---:|---:|---:|---:|
| Copy resistor and LED | 12.91 µs | 0.60 µs | −95.4% (−95.5 to −95.3%) | 15/15 |
| Repeat same snapped drag | 3.65 µs | 0.010 µs | −99.74% (−99.74 to −99.73%) | 15/15 |
| Move to another grid cell | 14.47 µs | 19.10 µs | +31.7% (+29.6 to +33.8%) | 0/15 |
| Validate and describe RGB circuit | 77.92 µs | 67.34 µs | −13.3% (−13.7 to −12.8%) | 15/15 |
| Prepare Uno simulation snapshot | 192.27 µs | 168.31 µs | −12.8% (−13.3 to −12.3%) | 15/15 |
| Route all 17 wires | 2.498 ms | 2.522 ms | +0.7% (+0.2 to +1.9%) | 3/15 |
| Sketch frame | 51.09 µs | 51.72 µs | +1.2% (+0.3 to +1.7%) | 2/15 |
| RGB circuit frame | 97.91 µs | 97.25 µs | −0.2% (−1.9 to +0.9%) | 9/15 |

The copy command retains selected parts and their internal wires. Repeated drag events can now reuse a preview. The 10 ns result measures just that early return. Moving across cells rebuilds the diagram, including its new connected-pin index. Profiling that index separately would test whether it explains the regression. Routing and drawing are outside both drag measurements.

With this fixture, roughly 56% of drag updates would need to reuse a position to offset the extra cost of changed positions. This estimate uses the two median time differences. Actual pointer-event distributions were not measured.

## Window and binary measurements

| Metric | Before | After |
|---|---:|---:|
| Warm launch to window mapped, median | 43.73 ms | 43.60 ms |
| Warm launch, p95 | 49.41 ms | 48.48 ms |
| Idle proportional memory, median | 96,087 KiB | 95,923 KiB |
| Idle resident memory, median | 163,136 KiB | 162,868 KiB |
| Stripped executable | 9,848,464 bytes | 9,839,544 bytes |

Startup was effectively unchanged. Across 30 alternating pairs after one warm-up pair, the median paired change was −0.18% and the middle half ranged from −2.43% to +1.25%. The new build won 16 pairs. The executable shrank by 8,920 bytes (0.09%).

A private Sway 1.12 session used a 1366 × 850 headless output, Pixman, software GL and empty temporary sketchbooks. Timing ended at the compositor’s new-window event. Sway reported that its optional wallpaper utility was missing. Both builds mapped successfully. Three separate idle launches per build settled for one second before five seconds of CPU sampling and a memory reading from Linux smaps_rollup. Both builds recorded zero additional CPU ticks in each interval. These short samples cannot establish a sustained CPU or memory improvement.

## Method and reproduction

The baseline is the saved working tree immediately before the second cleanup, including the first UI refactor. The candidate is the working tree immediately afterward. Both share Git base `a7a9ad699f15237aff312034f260ecae1429596f`. Neither snapshot is identical to that commit.

- Linux x86-64 7.3.6-17-omarchy, Intel Core i5-13420H, powersave governor, rustc 1.99.1. Both builds used the same locked dependencies and release profile. No network, provider, firmware compiler or physical device was involved.
- Each CPU run used a fresh release test process on logical CPU 2, alternating version order and discarding one warm-up pair. Each operation warmed up ten times, then ran in batches of 32 for at least 110 ms. Results use elapsed time per iteration. Other host activity and CPU frequency were uncontrolled.
- The [RGB fixture](../fixtures/multi.json) has 11 parts including the Uno. Copy and drag use r1 and red. Drag repeats a fixed offset or alternates offsets 20 units apart. Routing starts with empty routes and runs to completion. The UI tests run 12 settling frames per view, then measure egui layout, dialogs and draft checks at 1362 × 822 without GPU presentation. These timings do not measure FPS, input latency, agent inference or firmware execution.
- The local reproduction bundle is under `target/refactor-bench/`. Run `bash target/refactor-bench/reproduce.sh` from the trusted checkout with cached Cargo sources, Python 3, taskset and Sway. The script rebuilds both snapshots in temporary folders and prints their location. Raw data are in `samples.csv` and `windows.jsonl`. The bundle is a local build artifact and can be removed by Cargo clean.
- SHA-256 of the sorted source checksum listing, produced by the reproduction script, was `2b0dbdcce0393c9c2451b71c33fc49250443404fe5204ec130e1b54f997f1498` before and `cabadb1c5197dd105a77678e6202308ed271713e3722af199edf33414a974e4a` after. The UI lockfile SHA-256 was `5c9687ac9ec9fb505d313b51c365537d7afaffbceaadaa67ef989e2d90fda691`.

## Logic analyzer

Linux x86-64, 19 December 2026. The release benchmark uses the
[RGB circuit and synthetic capture](src/tests.rs), both sidebars open,
the pin inspector selected, a 1362 × 822 viewport and a 452-point output
panel. Six digital lanes toggle at different rates and two analog lanes
ramp in opposite directions. Records are 100 ticks apart at 16 MHz.
The pointer moves across the plot. Each sample times one egui frame and
tessellation, excluding data generation, simulator execution, GPU work,
presentation and input latency.

| Eight visible lanes | Median frame | 95th percentile |
|---|---:|---:|
| One new record before each frame, ending at 65,536 | 10.525 ms | 12.110 ms |
| Inspecting the same 65,536 records | 3.508 ms | 4.121 ms |

Values are the medians of the five per-process statistics. Each process
ran the growing case first and then the fixed case. Each case discarded
12 settling frames and measured 100. On fixed data the renderer reuses
waveform shapes. Changing the signal, time range, lane rectangle or visible
record count rebuilds them. Cursor positions and readouts update independently.
The benchmark measures two workloads on the same build. Timings vary with
host load and CPU frequency.

Reproduce from `rust-ui/` on Linux with cached dependencies. The recorded
runs used logical CPU 2 of an Intel Core i5-13420H, the powersave governor
and rustc 1.99.1. The test needs no display, firmware tools or hardware.

```sh
for run in 1 2 3 4 5; do
  taskset -c 2 cargo test --release --locked --offline analyzer_full_buffer_benchmark -- --ignored --nocapture
done
```

## Serial monitor

Linux x86-64, 20 December 2026, rustc 1.99.1. The release benchmark
renders a 780 × 400 egui panel with a moving pointer. Each frame advances
the retained window by 240 bytes over synthetic 120-byte CRLF records.
The test discards four frames and measures 20 per size. Times include
layout and tessellation, exclude buffer preparation, GPU presentation
and serial I/O, and use the lower median and nearest-rank p95.

| History | Previous median / p95 | Visible rows median / p95 |
|---|---:|---:|
| 64 KiB | 1.522 / 1.695 ms | 0.120 / 0.131 ms |
| 512 KiB | 12.872 / 13.852 ms | 0.536 / 0.566 ms |
| 1 MiB | 25.613 / 27.921 ms | 1.026 / 1.267 ms |

The baseline used the serial view from commit `43852a3` with the same
benchmark added in a private copy. The working tree ran second. These
are single runs with uncontrolled host load. Visible rows limit text
layout. Filtering and formatting still scan the retained history.
A single very long line can still be expensive. Reproduce the current
measurement from `rust-ui/` with

```sh
cargo test --release --offline --locked serial_render_benchmark -- --ignored --nocapture
```

### Live input observations

The [ESP32 stream fixture](../fixtures/esp32-stream.ino) drove the release
GUI at 115200 baud in private headless Sway 1.12, 1280 × 800, Pixman
and software GL. A virtual pointer toggled the timestamps button ten
times per group. Elapsed time ran from button release to the first
compositor screenshot showing the expected icon color. This includes
capture overhead and excludes physical display and input hardware.

| Bytes displayed after group | Median | Maximum |
|---|---:|---:|
| 53,894 | 23 ms | 24 ms |
| 540,836 | 23 ms | 27 ms |
| 1,097,517 | 23 ms | 34 ms |

All 30 toggles were observed. The compositor exited after the last
group, before the final record. Another session with a taller panel
had one 217 ms sample during a concurrent test build. The cause was
not isolated. These small samples do not establish a latency bound.

A follow-up session ended during the stream. In a separate, timed
compositor session, the reidentified CP2102 repeated a fragment from the
previous stream and the receive warning appeared. The GUI remained
usable as the new records replaced that history. Filtering for `SF 047`
initially showed indices 0470 through 0479. At completion only 0478 and
0479 matched, as expected when the first 57,344 bytes of 120-byte records
have rotated out. Clearing search showed `SF 9215`. The total of 4,304,736
bytes includes the initial burst. These checks establish the visible
cutoff and tail only. Clipboard retrieval failed in the private session,
so the full contents were not compared. Manual disconnect freed the tty.

## Idle memory breakdown

Linux x86-64, 20 December 2026, commit `3c2786e`, rustc 1.99.1 (`58cf8f9c3`),
Omarchy (`7.3.8-4-omarchy`), Intel Core i5-13420H, 15 GiB RAM, Intel UHD
Graphics (`8086:a7a8`, `/dev/dri/renderD128`). Single 60 s idle sample per
variant in a private Sway 1.12 headless session (`1280×800`, 1× scale,
`WLR_RENDERER=gles2`, empty `0700` sketchbook, 1 s settle before sampling).
Values from `/proc/<pid>/smaps_rollup` and `/proc/<pid>/smaps` (1 MiB = 1,024 KiB).

| Variant | Executable | RSS | PSS | Private (`Private_Dirty`) | Idle CPU |
|---|---:|---:|---:|---:|---:|
| `siflux` (default release) | 11.91 MB | 107,188 KiB | 43,300 KiB | 30,092 KiB | 0.00% |
| `siflux` (`__EGL_VENDOR_LIBRARY_FILENAMES=.../50_mesa.json`) | 11.91 MB | 66,016 KiB | 33,542 KiB | 23,220 KiB | 0.00% |
| `hello` (blank eframe window, one text box) | 7.55 MB | 98,336 KiB | 34,771 KiB | 24,452 KiB | 0.00% |
| `hello` (Mesa only) | 7.55 MB | 57,252 KiB | 25,088 KiB | 17,576 KiB | 0.00% |
| `siflux` (`opt-level=s`, fat LTO, `codegen-units=1`) | 7.95 MB | 104,832 KiB | 41,013 KiB | 29,988 KiB | 0.00% |
| `siflux` (Mesa only, size-optimized) | 7.95 MB | 63,696 KiB | 31,259 KiB | 23,100 KiB | 0.00% |
| `siflux` (`MALLOC_ARENA_MAX=2`) | 11.91 MB | 107,324 KiB | 43,504 KiB | 30,076 KiB | 0.00% |

For the default `siflux` sample, RSS breaks down into `nvidia-utils` libraries
(39,068 KiB, loaded by GLVND despite no active NVIDIA device), Mesa/LLVM
(30,764 KiB), anonymous heap/mappings (21,144 KiB), the executable
(8,548 KiB) and other system libraries (7,664 KiB). A separate live Hyprland
window (~1 h old, `astra_test` open) measured 112,732 KiB RSS, 49,550 KiB PSS
and 34,636 KiB private dirty.

`GOAL.txt` was updated to track **idle private memory <40 MB** while
continuing to report RSS and PSS separately. These single headless samples do
not substitute for real-desktop idle CPU, cold-launch, renderer-comparison or
multi-run plateau measurements; M3 remains open.

## Live Hyprland desktop sample

Linux x86-64, 20 December 2026, Hyprland 0.57.2 (`eDP-1`, 1920×1080 at 144 Hz,
scale 1, Intel UHD Graphics `8086:a7a8`, `/dev/dri/renderD128`). Isolated
empty `0700` sketchbook launched silently on workspace 9 using the release
binary built from `3c2786e` (HEAD `915321c` contains docs-only changes on top).

| Metric | Value | Target |
|---|---:|---:|
| Warm launch to `openwindow`, median (30 runs, 2 warm-ups) | 52.32 ms | <500 ms |
| Warm launch, p95 / min / max | 55.18 / 49.27 / 56.81 ms | — |
| Idle CPU over 60 s (4 ticks at 100 Hz) | 0.067% of one core | <1% |
| Idle RSS (after 60 s) | 108,308 KiB | reported only |
| Idle PSS (after 60 s) | 45,622 KiB | reported only |
| Idle private (`Private_Dirty`, after 60 s) | 30,804 KiB | <40 MB |
| Threads | 7 | — |

Warm launch measured wall time from `hyprctl eval` dispatch of
`hl.dsp.exec_cmd(..., {workspace = '9 silent'})` to Hyprland IPC
`openwindow>>` on workspace 9, so it includes IPC dispatch overhead. Setting
`.with_app_id("siflux")` on `ViewportBuilder` fixed the empty Wayland `class` /
`initialClass` on Hyprland (now `"siflux"` on both Wayland and Xwayland).

## M3 Linux resource and workflow checks · 20 December 2026

Same machine (`i5-13420H`, 15 GiB RAM, Intel UHD `8086:a7a8`, Omarchy
`7.3.8-4-omarchy`, rustc 1.99.1, release build with `app_id = "siflux"`):

- **5-repetition memory plateau** (private Sway 1.12 GLES2, 1280×800, 5
  consecutive Uno **Run & Check** cycles on `fixtures/1hz.ino`, 2 s settle
  each):
  - Baseline: 108,160 KiB RSS, 43,931 KiB PSS, 30,624 KiB private, 6 threads.
  - Rep 1 → Rep 5: private `30,876 → 30,880 → 30,896 → 30,900 → 30,904 KiB`
    (+28 KiB total across reps 2–5; RSS `108,756 → 108,784 KiB`, 6 threads).
- **Compile comparison vs standalone `arduino-cli`** (5 measured runs after 1
  warm-up on `fixtures/1hz.ino`, `--clean --jobs 2 --fqbn arduino:avr:uno`,
  5 ms process-tree RSS polling):
  - Standalone `arduino-cli`: median **970.7 ms** (910–1,071 ms), max peak tree
    RSS **83,604 KiB**.
  - SiFlux GUI Build: median **1,115 ms** internal `build.json` (1,026–1,351 ms;
    1,098 ms child, 1,358 ms from click), max peak tree RSS **194,072 KiB**
    (~108 MiB GUI + ~82 MiB CLI).
  - All 5/5 standalone and 5/5 GUI builds produced identical HEX SHA-256
    `52e837a2e95e979aa06c9f6d42beff1ed12eb059266ae4cf20f2400fc130b8a8`.
- **1 MB/s serial replay for 60 s** (`cargo test --release --offline --locked
  serial_replay_1mbps_60s -- --ignored --nocapture`, 60 Hz / 3,600 frames,
  60,000,000 bytes total):
  - Retained ring stayed bounded at **1,048,576 bytes** (1 MiB) with
    **58,951,424 omitted** rendered visibly in the UI.
  - Memory flat from t=20 s to t=60 s: RSS `17,940 → 17,976 KiB`, private
    `10,260 → 10,296 KiB`.
  - Layout + tessellation frame time: median **4.046 ms**, p95 **5.817 ms**,
    max 17.440 ms.
- **Display & renderer paths**:
  - Live Hyprland Wayland (`glow`, Intel UHD): 30,804 KiB private, 45,622 KiB
    PSS, 108,308 KiB RSS, 7 threads, 0.067% idle CPU.
  - Live Hyprland X11 (`Xwayland`, `DISPLAY=:0`, `glow`, Intel UHD, 10 s idle):
    24,056 KiB private, 31,372 KiB PSS, 68,860 KiB RSS, 6 threads, `class: "siflux"`.
  - Software GL (`glow`, `LIBGL_ALWAYS_SOFTWARE=1`, 10 s idle): 47,092 KiB
    private, 93,799 KiB PSS, 158,848 KiB RSS, 27 threads (llvmpipe).
- **Interactive workflow pass** (private Sway 1.12 GLES2, Intel UHD):
  - Verified multi-file project (`wf_multi.ino` + `helper.h`), Wayland
    clipboard paste (`wl-copy` → `Ctrl+V`), undo (`Ctrl+Z`), search (`Ctrl+F`),
    failed Uno build with diagnostic banner (`Failed · F8 diagnostic`),
    unsaved-change `.rust-draft` recovery after `SIGKILL`, and live 2× HiDPI
    scaling.
  - Minor note: `arduino-cli` ANSI color escapes appear in raw build output.

Deferred: standalone X11/Xorg, IME/accessibility qualification, and Windows/macOS hosts. M3 passed on Linux Wayland x86-64.
