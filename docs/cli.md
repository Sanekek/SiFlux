# Command line

`embedded-lab` runs four fixed Uno sketches and scores D13 in the [AVR simulator](avr.md). It takes
no project files or paths. Set `SIFLUX_TOOLS` to an [installed tool folder](setup.md).

```sh
cargo build --release --workspace
target/release/embedded-lab 2hz
target/release/embedded-lab replay < tests/recorded/1hz.json
```

| Command | Runs |
| --- | --- |
| `2hz`, `1hz`, `stuck-high`, `pullup` | One fixture. Only `2hz` passes |
| `button` | The button and LED kit |
| `replay` | Scores a saved trace from stdin, up to 16 MB. Needs no tools |

Each run prints one JSON line. Exit codes: 0 pass, 1 fail, 2 inconclusive, 3
execution error. Runs are kept in `runs/` in the tool folder, newest 64. Builds
stop after 120 s and simulations after 30 s. A run with an `incomplete` file did
not finish.

## Scoring

The [scorer](../src/scoring.rs) reads only pin direction and level. It ignores
the first 0.5 s of four virtual seconds, then checks every full period: 495–505
ms, 49–51% high, one fall, output throughout and at least five periods. Missing
data is never a pass. The `1hz` sketch prints `PASS 2 Hz` over UART and still
fails.
