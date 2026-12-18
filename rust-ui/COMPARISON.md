# Historical Linux desktop comparison · 2026-12-15

**Historical provenance only.** These measurements compare the current Rust
desktop at that time with the removed Qt/C++ prototype. Qt has since been
removed: there is no Qt frontend, dependency, fallback or development target.
The Qt numbers are historical records and do not count as Rust coverage. The
comparison scripts, Qt build and Qt benchmark tools were removed; only the
measurements and their provenance remain. Rust is the sole desktop frontend
and the authoritative desktop application. Current Rust measurements and
provenance are documented separately in [PERFORMANCE.md](PERFORMANCE.md).

## Release builds

The startup, memory, size and blank-window measurements below cover the
initial Rust release sample and the historical Qt baseline. The later circuit
changes have separate display checks below. Resource measurements have not
been repeated for those changes.

| Metric | Qt 6.12.1 / C++ (historical, removed) | eframe 0.33.3 / Rust |
| --- | ---: | ---: |
| Warm window map, median | 116.3 ms | 111.4 ms |
| Warm window map, p95 | 150.9 ms | 131.9 ms |
| Main process RSS after 60 s | 55.4 MiB | 149.7 MiB |
| Proportional set size | 34.8 MiB | 89.7 MiB |
| Idle CPU, % of one core | 0.43% | 0.00%¹ |
| Stripped executable | 2.37 MiB | 8.96 MiB |

¹ No CPU ticks were recorded for Rust in the sample. This is a measurement limit.

The 4.8 ms difference between medians is small relative to run-to-run
variation. Both missed the 50 MB RSS target in this software-rendered
session. The executable counts exclude shared libraries and exclude separately
provisioned compilers and simulators. The Rust build embeds its UI library and
fallback fonts. The desktop builds have
[different feature coverage](README.md#scope-and-checks).

Omarchy 4.6.1, Linux x86-64, i5-13420H, 15.2 GiB usable RAM, Rust 1.99.1,
GCC 16.2.1, historical CMake Release and Cargo release. Private Sway 1.12
headless Wayland, Pixman, 1366×850 at 1×, software GL forced. Empty private
books, all panes visible, untitled sketch. No build, provider, simulator or
device activity in the applications. Sway warned about the missing optional
wallpaper helper and logged an IPC disconnect on teardown after all
measurements. Both app windows mapped.

One warm-up per executable, then 30 launches each, alternating order.
Elapsed time from immediately before process creation to Sway's new
window notification for that PID. Nearest-rank p95. No fresh-boot or
first-interactive timing. One further launch per app, one second to
settle, then 60 seconds idle. CPU uses process user and system clock
ticks. RSS and PSS come from Linux smaps_rollup. This small sample
does not establish peak memory, real GPU cost, editing latency or
the [M3 resource gate](../ROADMAP.md#m3--native-desktop-and-resource-gate).

**Historical reproduction note.** The comparison was originally driven by
removed comparison tooling and a removed Qt build target. Those files and
commands no longer exist and must not be used. The numbers above are
retained as immutable historical provenance. No active Qt reproduction path
remains.

## Visual comparison

**Historical capture comparison.** The Qt images below came from the removed
Qt prototype and are retained as provenance only.

| Sway output | Blank editor | New Uno circuit |
| --- | ---: | ---: |
| 1366×850 | 99.44% | 98.57% |
| 1244×828 | 99.37% | 98.56% |

For each resolution the historical comparison launched each frontend
separately with a fresh private home, sketchbook and XDG data directory, the
host JetBrains Mono Nerd Font, all panes visible and a tiled window. It
captured the initial window and **File → New circuit** with grim after layout
settles. The comparison used a temporary removed Qt harness triggering that
same menu action and Ctrl+Alt+N in Rust. The smaller output gives a 1240×800
client area. Each pair was compared with
`magick compare -metric MAE qt.png rust.png null:`. The percentage is 100 times
one minus the normalized mean absolute channel error in parentheses, over the
full output including compositor decorations. Uniform backgrounds contribute
heavily. This is not the percentage of identical pixels or a functional
equivalence test.

At measurement time, differences included glyph rasterization, the then-offline
sidebar, scrollbars, some control geometry and grid rendering. Populated
circuits, dialogs, saved layouts, different fonts and other scales are outside
this comparison. No Qt evidence was replaced.

## Populated circuit check

Linux x86-64 release builds, private Sway Wayland at 1366×850, 1×,
software rendering and the host font above. Both editors loaded the
[same 11 parts and 17 wires](../fixtures/multi.json). The removed Qt test
launcher loaded the fixture into a new circuit and selected r1. The Rust
desktop opened **Tools → RGB example**. Virtual pointer and keyboard input
exercised the following sequence on both windows during that historical
comparison.

| State | Schematic region | Whole output |
| --- | ---: | ---: |
| Select r1 | 99.36% | 98.78% |
| Double-click its value | 99.07% | 98.77% |
| Type 4.7k | 99.16% | 98.79% |
| Press Enter | 99.37% | 98.77% |
| Drag a box around r1 and r2 | 99.35% | 98.77% |
| Press R | 99.36% | 98.77% |
| Drag a resistor from Parts, press R and drop | 99.35% | 98.77% |

These are color similarities using the same mean absolute error formula.
For the schematic column, both captures were cropped with
`magick input.png -crop 638x432+374+110 +repage board.png` before comparing.
This fixed region excludes the toolbar, properties pane and output.
It covers the drawing and grid, including empty space. Text antialiasing,
some symbol strokes, inactive controls, the right sidebar and menu contents
still differ. The comparison covers one fixture at one scale. It cannot
establish visual equivalence across the application.

The Rust router has changed since those captures. To check the current
RGB fixture independently of color, run both geometry tests from the
repository root. They check every bend and branch against the current
Rust coordinates and verify that crossings stay clear of corners and dots.

```sh
cargo test --manifest-path rust-ui/Cargo.toml --locked --offline canvas::geometry::rgb_
```

The Rust version [routes](src/route.rs) in schematic coordinates. The
[geometry test](src/canvas/geometry.rs) uses the reference 14 px monospace
advance for caption clearance. Other host font metrics can change the
visible space around text. No live tools, provider or devices took part.
M4 remains open for large designs, physical display and live interaction.
