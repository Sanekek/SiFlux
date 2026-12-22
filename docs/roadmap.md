# Roadmap

| Area | Works | Missing |
| --- | --- | --- |
| Editing, libraries, wiring | Yes | Drag latency on a crowded plan is unmeasured (goal: p95 at most 16.7 ms with 100 parts and 200 wires) |
| AVR simulation | All 19 boards | |
| ESP32 simulation | All 9 profiles. S2 is a prototype | |
| Assistant | [Five backends](assistant.md#verified-so-far) with live replies | The other backends, larger projects |
| MCP bridge | Offline tests | A real client against a running window |
| Uploads and serial | One Mega 2560, one classic ESP32 | Uno, native USB, other boards. See [hardware](hardware.md) |
| Measurement | | Compare D13 of the uploaded bytes with an external instrument |
| Release | | License, notices, support matrix |
| Windows, macOS | | Not started for the desktop |

## Budgets

| Measure | Target | Measured 2026-12-20 |
| --- | --- | --- |
| Warm start | < 500 ms | 52 ms |
| Idle private memory | < 40 MB | 30.1 MiB (44.6 PSS, 105.8 RSS) |
| Idle CPU | < 1% of a core | 0.067% |
| Editing | 60 Hz | Not measured on a crowded plan |

Reference machine: Core i5-13420H, Intel UHD, Hyprland Wayland. Software
rendering uses more memory. Run the ignored `*_benchmark` tests in release mode
before claiming a change in performance.

## Ideas

Measurable requirements that stay fixed during repairs, automatic search for
failing inputs, a timeline linking checks to pins and code, combined wiring and
code repairs, comparison of simulated with measured traces, on-chip debugging.
