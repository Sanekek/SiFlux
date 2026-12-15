# Linux desktop comparison · 2026-12-15

## Release builds

| Metric | Qt 6.12.1 / C++ | eframe 0.33.3 / Rust |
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
session. The executable counts exclude shared libraries, including Qt,
and exclude separately provisioned compilers and simulators. The Rust
build embeds its UI library and fallback fonts. The desktop builds have
[different feature coverage](README.md#scope-and-checks).

Omarchy 4.6.1, Linux x86-64, i5-13420H, 15.2 GiB usable RAM, Rust 1.99.1,
GCC 16.2.1, CMake Release and Cargo release. Private Sway 1.12 headless
Wayland, Pixman, 1366×850 at 1×, software GL forced. Empty private books,
all panes visible, untitled sketch. No build, provider, simulator or device
activity in the applications. Sway warned about the missing optional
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

Reproduce from the repository root with trusted local release builds,
Sway and Python 3. The [comparison script](compare.py) creates its own
temporary home and compositor and prints raw timings and idle counters.

```sh
cmake -S desktop -B target/m3 -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build target/m3 -j3
cargo build --release --locked --offline --manifest-path rust-ui/Cargo.toml
timeout 230 python3 rust-ui/compare.py
strip -o target/qt-stripped target/m3/siflux
strip -o target/rs-stripped rust-ui/target/release/siflux
wc -c target/qt-stripped target/rs-stripped
```

## Visual comparison

| Sway output | Blank editor | New Uno circuit |
| --- | ---: | ---: |
| 1366×850 | 99.44% | 98.57% |
| 1244×828 | 99.37% | 98.56% |

For each resolution launch each frontend separately with a fresh private
home, sketchbook and XDG data directory, the host JetBrains Mono Nerd
Font, all panes visible and a tiled window. Capture the initial window
and **File → New circuit** with grim after layout settles. The comparison
used a temporary Qt harness triggering that same menu action and
Ctrl+Alt+N in Rust. The smaller output gives a 1240×800 client area.
Compare each pair with `magick compare -metric MAE qt.png rust.png null:`.
The percentage is 100 times one minus the normalized mean absolute
channel error in parentheses, over the full output including compositor
decorations. Uniform backgrounds contribute heavily. This is not the
percentage of identical pixels or a functional equivalence test.

Remaining differences include glyph rasterization, the offline sidebar,
scrollbars, some control geometry and grid rendering. Populated circuits,
dialogs, saved layouts, different fonts and other scales are outside this
comparison. No Qt evidence was replaced.
