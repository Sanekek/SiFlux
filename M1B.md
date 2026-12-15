# M1b · Uno qualification

**Open, 2026-12-12.** Linux x86-64 passed the host-local checks. The [roadmap](ROADMAP.md#m1b--cross-platform-qualification) requires three native hosts and an evidence comparison. No physical device or AI service participates.

| Host | Offline Rust and replay | Real compile and simavr | Process control |
| --- | --- | --- | --- |
| Omarchy 4.6.1, Linux 7.3.6-17-omarchy x86-64 | Passed locally | 40/40 expected outcomes | Namespace and process group tests passed |
| Windows x86-64 | Pending | Pending | Job Object launcher awaits native tests |
| macOS Apple Silicon | Pending | Pending | POSIX supervisor exercised on Linux only |

## Recorded results

Each row covers ten independent clean builds and runs of the same trusted sketch. Every run matched its peers on the input, HEX, loaded bytes, normalized transition sequence, UART, full interval evaluation and verdict. Every run also matched both replay checks. See [run IDs, identity hashes, timings and memory samples](evidence/m1b/linux-x86_64/runs.json).

| D13 trace | Flash bytes from zero | Expected result | First violation in cycles | Median build / simulation |
| --- | ---: | --- | ---: | ---: |
| [2 Hz](evidence/m1b/linux-x86_64/2hz/trace.json) | 176 | Pass, 6 periods of 8,000,006 cycles | None | 383 / 353.5 ms |
| [1 Hz](evidence/m1b/linux-x86_64/1hz/trace.json) | 252 | Fail, 2 periods of 16,000,006 cycles | 32,183,295 | 383 / 353 ms |
| [Stuck high](evidence/m1b/linux-x86_64/stuck-high/trace.json) | 138 | Fail, zero periods | 64,000,000 | 373 / 222 ms |
| [Pull-up](evidence/m1b/linux-x86_64/pullup/trace.json) | 138 | Fail, D13 is an input | 8,000,000 | 378 / 221.5 ms |

Hand check of the static traces shows PINB5 high from cycle 17 in both. Only the stuck output sets DDRB5 at cycle 15. The pull-up therefore violates direction at 0.5 s. The complete stuck signal fails the count at 4 s. The [original timing calculations](README.md#what-was-checked) still apply, including the deceptive [UART bytes](evidence/m1b/linux-x86_64/1hz/uart.bin). These observations concern the simulated pin, with the same UART limitations as [M1a](README.md#why-the-1-hz-startup-moved).

Build and simulation times measure the tool invocations separately, excluding setup, HEX conversion and export. The release CLI was 942,512 bytes and the worker 141,672 bytes. Median warm launch through replay and exit was 895.5 µs across 40 runs, range 787–1,017 µs, including Python subprocess overhead. Highest observed process-tree RSS was 91,869,184 bytes. The sampler walks Linux /proc descendants every 5 ms plus sampling cost. Shared pages count multiple times and brief peaks can be missed. No desktop performance claim.

## Reproduce

Start in the project root. Use a trusted checkout with LF source files, stable Rust with Clippy and rustfmt, cached locked dependencies and Python 3.12+. The first checks require no Arduino setup. The guard test additionally uses the host C compiler.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
python3 tools/qualify.py --verify evidence/m1b/linux-x86_64
python3 tools/check_docs.py
python3 tests/integrity.py
python3 tests/guard.py
cargo build --release --locked --offline
```

On Linux, supply the [pinned local inputs](README.md#reproduce-offline) first. Keep the existing variable name for compatibility. Use a fresh root for each batch. The 64-attempt cap includes failures and gives room for the 40-run batch and explicit tests. No eviction or overwrite.

```sh
set -eu
export CARGO_NET_OFFLINE=true
base="$(mktemp -d)"
export M1A_HOME="$base/M1b µ"
export M1B_TEST_PYTHON="$(command -v python3)"
python3 tools/provision.py
cargo test --workspace --locked -- --ignored --test-threads=1 --nocapture
python3 tools/qualify.py --run "$base/linux-x86_64"
python3 tools/qualify.py --verify "$base/linux-x86_64"
```

For a single run use `target/release/embedded-lab 2hz`, `1hz`, `stuck-high` or `pullup`. Exit codes are 0 pass, 1 measured failure, 2 inconclusive and 3 execution error. The batch checker exits zero for a fully successful qualification exercise, including the three required firmware failures.

### Evidence contract

- `embedded-lab replay` takes one finite raw trace on stdin, at most 16 MB, in the format of the linked traces. Output is a schema 1 summary labeled replay. The scorer expects at most 100,000 transitions including reset. Unknown fields and malformed JSON are execution errors. Missing direction, loss, invalid coverage, redundant states and non-increasing times give an inconclusive result. A low-to-high transition into output mode exactly at the scoring boundary counts. Changing direction alone supplies no edge.
- [qualify.py](tools/qualify.py) independently pairs rise and fall timestamps and verifies the four expected outcomes, evidence digests and schema 1 evaluation. It checks raw HEX and flash against the manifest during live runs. Each export holds one representative manifest, trace and UART capture per case, plus ten run records containing hashes of stable manifest fields. Full results stay under `M1A_HOME/runs`. An incomplete export has no valid final run index. Firmware binaries stay private.
- A raw trace alone cannot reveal every silent deletion, such as removing two transitions together. Use the digest against a trusted manifest. Neither replay proves emulator fidelity or protects against someone able to rewrite the reference and evidence together.

### Failures and limits

Fourteen ordinary Rust tests and four opt-in tests passed on Linux, along with formatting, Clippy, release build and the independent verifier. Tests cover inclusive period and high-time bounds, one-cycle misses, scoring-boundary state, invalid order, dropped transitions, malformed and oversized replay, missing tools and bad sketch IDs. An actual CRLF sketch with a deliberate compiler error left an incomplete run with no published image or verdict. A prior success remained intact.

Each flooded pipe retained 1 MiB and counted 137 discarded bytes. Timeout and cancellation stopped a helper holding both log pipes with a live child. Cancellation through EOF took 10.42 ms in the final test. Separate Linux SIGINT and forced CLI death checks during compilation cleared the four observed descendants within 10 ms in the sampled runs. The verifier rejected a changed trace, a false stored verdict, a changed repetition hash and duplicated host evidence. Existing [execution limits](README.md#limits-and-test-results) apply. Only trusted inputs are supported.

## Native qualification still required

[Native CI](.github/workflows/offline.yml) prepares locked dependencies online, then runs Cargo offline, verifies saved Linux evidence and exercises the native supervisor. It uses a [pinned checkout action](https://github.com/actions/checkout/commit/de0fac2e4500dabe0009e67214ff5f5447ce83dd) and [native runner labels](https://docs.github.com/en/actions/reference/runners/github-hosted-runners). No workflow was dispatched. Real tool qualification requires explicitly prepared offline hosts.

1. Start with Windows x86-64. Use native x64 Python 3.13+ in a private local directory with restrictive inherited ACLs, Rust MSVC and MinGW-w64 UCRT GCC on the trusted setup PATH. Inspect worker and guard imports with `objdump -p` and run with the restricted PATH. [guard.c](tools/guard.c) joins a [kill-on-close Job Object](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) before starting the child. Test normal launch, Ctrl+C, abrupt CLI death, missing dependencies and child cleanup natively. Windows hard termination can leave an incomplete marker without a JSON response.
2. On Apple Silicon use native arm64 Rust and Python with Apple Clang. The pinned Arduino index supplies Intel macOS AVR GCC and ctags, so check translation availability before going offline. Record translated subprocesses explicitly. The supervisor closes the tool process group on loss of the control pipe. Validate native ownership, permissions and process cleanup.
3. On both hosts use a trusted private root with no symlinks or junctions. Stage the `common` and host-specific entries from [archives.json](tools/archives.json), simavr v1.7 and an independently verified native Arduino CLI 1.6.0 build at commit `50a0e80da`. Set `ARDUINO_ARCHIVES`, `SIMAVR_ARCHIVE`, `ARDUINO_CLI` and `ARDUINO_CLI_SHA256` to the archive directory, source archive, executable and trusted executable digest. Record that digest and its provenance. Linux uses the existing hardcoded CLI pin.
4. Disconnect networking externally before provisioning and live execution. Set `M1B_DISCONNECTED=1` only after checking connectivity is disabled. This is an operator assertion. Only Linux enforces network denial in the launcher. Set `M1A_HOME` to a fresh absolute path and `M1B_TEST_PYTHON` to the trusted interpreter. Run the above checks, provision, explicit tests and batch using a new output directory per host. Use `python` on Windows. Measure peak tree memory with native instrumentation and record the method alongside each output. The built-in RSS sampler is Linux-only and leaves null elsewhere.
5. With all three exports in one trusted checkout run the comparison below. It requires distinct native host identities, the same source, check, model, loaded ranges and bytes, and identical normalized GPIO and evaluations. Investigate any discrepancy before claiming parity.

```sh
python3 tools/qualify.py --verify evidence/m1b/linux-x86_64 windows-x86_64 macos-arm64
```

Only Linux is available here. The Windows cross-check lacked the MSVC Rust target and lib.exe. The Apple Silicon Rust target was installed, but ring's native build with Clang lacked the Apple SDK header TargetConditionals.h. Neither attempt could validate native loading, execution or cleanup.

## Dependencies and distribution

The [Linux manifest](evidence/m1b/linux-x86_64/2hz/manifest.json) records Arduino CLI 1.6.0, AVR core 1.8.8, AVR GCC 7.3.0-atmel3.6.1-arduino7 and simavr 1.7. Rust 1.99.1, GCC 16.2.1 and Python 3.14.10 produced the recorded set. All archive pins were checked against the local Arduino index. Windows and macOS packages have yet to be exercised.

The worker uses the unmodified ATmega328P core and its peripherals from the same [simavr archive](https://github.com/buserror/simavr/releases/tag/v1.7). A generated single-core registry avoids Make and the unused ELF reader. [Disabled GDB and VCD entry points](tools/disabled.c) terminate on unexpected use. Linux GCC and Clang 23.1.5 builds reproduced the original worker's GPIO and UART data for all four images. No Rust dependencies changed. The [license and distribution review](README.md#dependencies-and-licensing) remains open, including native compiler runtimes and any binary redistribution. No external publication.
