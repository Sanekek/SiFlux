# Delivery gates

**Linux desktop development targets [Rust](rust-ui/README.md).** The Qt prototype is scheduled for removal. Its [comparison](rust-ui/COMPARISON.md) and earlier milestone results are historical references. Assess M2b, M3 and M4 against the Rust desktop and shared engine. All three gates remain open.

M1a and M2 passed on Linux x86-64. M1b, M3 and M4 remain open. M2b is the next Linux priority before further digital simulation work. Later gates await approval. Each gate produces a reproducible procedure, fixtures, failure reports and a matrix of tested versions. Record unsupported combinations explicitly. A failed gate triggers a decision on the failed assumption before dependent work expands. Numbers below are proposed acceptance thresholds.

## M1a · First implementation task, Linux x86-64 only

**Passed · 2026-12-12.** Arduino CLI 1.6.0, AVR core 1.8.8 and upstream simavr 1.7 produced six passing periods at 2 Hz and a 1 Hz period failure at cycle 32,183,295 despite a false UART success message. The previous interpreter and simavr agreed on every complete interval. The UART startup difference is documented in the [results and reproduction notes](README.md#why-the-1-hz-startup-moved).

Can an agent learn exactly why real firmware fails from a compact observation independent of UART?

- After approval, check license compatibility and record versions of explicitly provisioned Arduino CLI, AVR core and simavr. Use one small stable Rust library/CLI package and only the minimal native observation helper needed. Accept only two bundled trusted sketches by fixture ID. No downloads during execution.
- Compile and run the 2 Hz and deceptive 1 Hz cases once each offline. Apply M1b items 1–3 on Linux, the verdict rules in item 4 and the fresh directories, time and output limits in item 6. Stop descendants on cancellation or timeout.
- Save a manifest and raw trace per case. Emit one JSON summary per run (at most 4 KiB) with pin, verdict, expected and measured interval, first violation time if any, and evidence references. Require pass and timing failure respectively. Confirm the failing fixture emits a false success message separately. Hand-check one complete period in each trace.
- Deliver exact reproduction commands, prerequisites, limitations and offline Rust scorer tests for valid, slow, missing-direction and truncated traces. Run AGENTS.md Rust checks. If blocked, document the failing dependency and smallest reproduction. No mock substitution.

Stop here. No general project loader, cross-platform harness, MCP, GUI, hardware, analog solver or isolation framework in this task.

## M1b · Cross-platform qualification

**Open · 2026-12-12.** [Linux results and native runner procedure](M1B.md) cover 40 clean builds, deterministic GPIO, two replay checks, failure tests and resource samples. Native Windows and macOS execution, cross-host comparison, CI results and redistribution review remain outstanding.

Extend M1a on native runners. Prioritize Windows loader and build risks. A host failure blocks claims for that host and stable release. Other proven configurations can proceed.

1. Use Linux x86-64, Windows x86-64 and Apple Silicon macOS native runners. Record OS, architecture, compiler, Arduino CLI, AVR core, tool versions and emulator revision. Provision explicitly. With networking disabled, compile a trusted classic Uno sketch at 16 MHz using arduino:avr:uno. Missing dependencies must fail without installation. Run ordinary locked Rust tests without Arduino or an emulator.
2. Run the actual compiled application in the emulator from reset, excluding bootloader and physical startup effects. Record the loaded flash ranges and digest, ELF or HEX digest, source and test digests, flags, clock, reset assumptions and backend identity. Verify D13 maps to PB5. Capture direction and level changes with integer cycle timestamps. No serial-derived edges. Retain raw trace and a versioned JSON report readable by a separate replay check.
3. Observe [0, 4) virtual seconds. Discard the first 0.5 s for scoring. Require continuous output mode thereafter, at least five complete rising-to-rising intervals and exactly one fall per interval. Check **every** complete interval for 495–505 ms period and 49–51% high time, inclusive. Include transitions and initial state at the scoring boundary. Ignore partial cycles only at the window ends. Report any measured interval violation before insufficient cycle count. Report first offending time, expected range and observed value.
4. Real sketches must pass at 2 Hz, fail at 1 Hz even while claiming success over UART, fail stuck high and fail input with pull-up. Independently hand-check a small reference trace. Replay tests cover inclusive bounds, one cycle outside each bound, missing direction, reversed timestamps and dropped edges. A complete stuck trace fails. Missing coverage, trace loss or unsupported observation is inconclusive. A build or runner error is an execution error. Only a pass exits zero.
5. Repeat each real case ten times per host with fixed inputs. Require identical normalized edge sequences and verdicts within each configuration. Compare across hosts using the same loaded bytes and model revision. Explain discrepancies before declaring parity. Exclude wall time and host paths from trace equality. Replay saved traces without tools and reproduce verdicts.
6. Test malformed input, bad sketch, missing tool, stale artifact after failure, output flood, timeout and cancellation of a helper with a child. Use a fresh output directory per run. Default limits for this fixture are 120 s for build, 30 s for simulation, 1 MiB retained per log stream and 100,000 trace events. Drain excess logs with counts. Stop on trace overflow. Verify cleanup within 5 s of cancellation. Record release startup, peak tree memory, artifact size and simulation wall time.

M1b passes only with actual tool and emulator results on all three hosts. Publish the reproduction procedure and evidence with reviewed redistribution rights.

## M2 · Local agent and manual parity

**Passed on Linux x86-64 · 2026-12-12.** The [restricted Uno exercise](M2.md) passed on the second build through local MCP. The manual CLI and scripted clients reproduced the measurements. No provider adapters, embedded sign-in, arbitrary projects or physical access. Other hosts await qualification.

Start after M1a on Linux alongside M1b. Require the restricted agent controls in AGENTS.md before exposure. Use a trusted exercise with explicitly bounded source edits. Reject untrusted submissions without isolation. Expose capabilities, validated build and check, run status, cancellation and paged evidence through local MCP stdio. Keep edits in the user's editor or restricted agent workspace. Bind the test digest outside that workspace. Require trusted session policy for permitted source changes and build execution.

- Replay identical requests through CLI and an MCP client. Compare normalized results, unsupported operations and errors. Test malformed frames, disconnect, oversized requests, path escapes, stale run IDs, injected log instructions and denied physical requests. No listener or protocol noise.
- Demonstrate one external agent correcting the 1 Hz fixture within three build attempts and five minutes, with one active run and at most 32 KiB per evidence page. Preserve before and after results. Test exhaustion with a scripted client. Reproduce manually offline without credentials. Report agent and model separately from deterministic CI.

## M2b · AI Agent Interface

**Open · Linux first.** [Project agent](M3.md#project-agent) supports reviewed multi-file and wiring changes, operator-approved builds, fixed checks and [sampled GPIO and UART](M4.md#sample-pins-and-uart). Scripted Linux tests exercised real Uno builds and simulation. Signed-in repair remains open. The [Codex sidebar](M3.md#codex-sidebar) supports text chat through the separately installed CLI. Scripted chat and restricted CLI launch checks passed on Linux x86-64. The [one-request source preview](M3.md#share-selected-sketch-code) passed scripted tests for highlighted text and selected tabs. The sidebar supplies the SiFlux role, board and view. In **Current view** with code open, normal sends with **Share and edit** checked authorize one undoable change to the displayed source tab. The sidebar supports keyboard sending, immediate display of outgoing messages, distinct author styles, searchable in-memory sessions and a one-edit action in the attachment preview. [Source diff review](M3.md#review-a-codex-edit) passed scripted acceptance, rejection, stale revision and undo tests. [Model and reasoning selection, usage reporting, model-specific context estimates and scoped Auto edits](M3.md#codex-controls-and-usage) have scripted Linux coverage. [Saving an approved active-file edit](M3.md#write-the-active-file) and [read-only wiring, build, simulation and UART previews](M3.md#share-evidence) passed scripted Linux checks. [On-canvas circuit review](M3.md#review-a-circuit-change) passed [scripted Linux checks](M4.md#circuit-proposals) for revision checks, rejection, acceptance and undo on the M4 button fixture and custom plans. Signed-in replies, live quotas and the repair exercise remain open. Let users connect an external agent, share selected context, review proposed changes and reproduce the agent’s results. Keep the editor usable offline with no agent running.

- Show connection state, available agents and model selection where supported. Keep the first implementation Codex-only. The [M2 tools](M2.md) expose local operations over MCP stdio. Embedded chat requires a separately verified client interface. Follow the [integration decision](REVIEW.md#agent-autonomy-and-physical-access). Keep direct provider connectors disabled and sign-in in official clients. Verify official APIs, terms and policies before enabling any integration.
- Preview exactly which sketch files, circuit nets, diagnostics and trace excerpts will be shared. Require user approval before sharing. Exclude credentials, host paths and unrelated files.
- Show code diffs and [M4 wiring changes](M4.md) against a specific revision. Let users accept or reject proposals. Reject stale edits and enforce existing tool permissions and build budgets independently of chat. Keep physical operations disabled.
- Stream activity, errors and simulation results with links to measured evidence. Distinguish agent explanations from check verdicts. Bound session history, flag truncation and support cancellation and disconnect.

**Acceptance.** First exercise the sidebar offline with a scripted client. Test rejected context sharing, stale and declined changes, missing clients, cancellation, disconnect and history limits. Then demonstrate one supported external agent repairing the M2 fixture within the original budget. Reproduce the result manually with the unchanged check. Verify wiring preview, rejection and approved edits on the M4 button fixture. Record client and model versions, unsupported capabilities and remaining isolation limits separately from mock results.

## M3 · Native desktop and resource gate

**Open · 2026-12-12.** [Native prototype and measurements](M3.md) cover a Qt Widgets editor, offline Uno build, simulation, diagnostics, cancellation, UART replay and [live simulated UART0 output](M4.md#live-serial-monitor) on Linux x86-64. [Wayland and XWayland checks](M3.md#linux-display-checks) passed with a private software compositor. The normal host theme exceeds the idle RSS target. Physical display tests, standalone Xorg, cold launches, renderer comparison, other hosts and live device operations remain unqualified. M5a controls must pass before enabling physical access.

Start the editor independently. Use M1a for traces and M5a for devices. Without AI or an external editor, create and reopen a multi-file sketch, edit with highlighting, search and undo, select board and port, build, jump from a diagnostic to source, fix, cancel, upload and monitor serial at selectable baud. Test unsaved-change recovery. Inspect a trace and locate a failed interval. Verify keyboard navigation, scaling, IME input, clipboard and error recovery on Wayland, X11, Windows and macOS. No idle simulator or compiler.

- Compare minimal eframe renderers on named machines. Record CPU, RAM, GPU, driver, display scale, OS and build flags. Measure launch to first interactive frame for 10 fresh-boot and 30 warm starts separately. Apply GOAL.txt budgets to cold median, stripped app bytes and median idle RSS or working set after 60 s. Report p95, platform memory definitions, total installation and peak process tree separately.
- Target under 1% of one core over 60 s idle. Replay 1 MB/s for 60 s with a bounded ring and visible loss counts. Verify memory plateaus over five repetitions. Compare equivalent compile workloads with standalone Arduino CLI. Investigate missed budgets before adding features.

## M4 · Digital circuit workspace

**Open · 2026-12-13.** The [Uno button kit](M4.md) remains a fixture for Qt tests, the CLI and local MCP on Linux x86-64; the desktop no longer creates it. The experimental M3 desktop supports [custom wiring plans](M4.md#create-a-custom-circuit) with static checks. The desktop supports [independent digital contacts and LEDs](M4.md#multiple-controls) on validated custom nets. The three-input, three-LED sketch passed in simavr on Linux x86-64 with offscreen Qt, Wayland and XWayland at both scales. The desktop supports reviewed Codex proposals for custom plans. Local MCP wiring edits and automatic circuit scoring remain limited to the button kit. Measured simulated GPIO and offscreen rendering meet the example targets. The [simultaneous contact checks](M4.md#simultaneous-contacts) passed all 56 directed transitions for this fixture and a fixed-cycle replay. Native display and cross-host measurements, other injection schedules and the M3 resource decision remain open.

Start graph tests independently. Integrate simulation after M1a, agent edits after M2 and canvas after M3. Add versioned parts, pins, nets and separate layout. Build a button-input and resistor/LED-output example visually and through validated agent edits. Save, reopen and reorder files without changing connectivity or results. Reject stale edits. Undo restores the original graph.

- Test floating inputs, incompatible known voltage domains, driver conflicts, missing pins and zero-time oscillation. Simultaneous events produce identical traces regardless of file order. Inject a timed button sequence and verify the resulting output through the net. Label LED indication qualitative.
- Benchmark continuous pan and zoom for 30 s at 1080p with 100 parts and 200 wires. Target p95 frame work time at most 16.7 ms on each reference host. Repeat during trace ingestion.

## M5a · Early physical Uno and ESP32

Start alongside M1b and M2 using the proven build path. No emulator dependency. Qualify one exact ESP32 development board and one classic Uno. Record board revision, USB bridge, profile, pinned Arduino core and uploader. Before any live port access apply AGENTS.md hardware controls and pass the following denial tests.

- Before live use, test denial, expired or reused consent, swapped image, competing processes, port reuse, disconnect, reset on open and interrupted upload with fakes. Reject unverified identity and require fresh authorization after loss. Keep agent hardware operations disabled until enforcement is demonstrated.
- For each board build offline, authorize the complete flash manifest, upload without rebuilding and observe a distinct serial marker. Bind all image digests, offsets, board options and affected regions to consent. Reject changed partitions or unexpected erase requests. Exercise monitor handoff and idle unplug recovery. A marker confirms communication only. No ESP32 emulation, ESP-IDF adapter or probe required.

## M5b · Independent bench verification

Requires M5a and qualified Uno traces for each tested host.

- On each host, record exact Uno revision, driver, uploader, port identity and independent instrument setup. Flash the selected application bytes without rebuilding. Record upload and any supported readback separately. Capture serial data and an external D13 trace with documented threshold, timebase, sampling rate and uncertainty. Align a stable observation window and apply M1b timing bounds. Require a passing and a deliberately failing image. Mark boundary ambiguity inconclusive. Demonstrate clean monitor handoff and recovery after unplug on an idle device.

## A1 · Early analog experiment

Independent, separately approved Linux experiment. Run an existing ngspice executable offline on fixed trusted netlists. Compare a DC divider to its analytic voltage within 0.1% and RC charging at one time constant within 1% of the analytic value. Halve the maximum step and require both runs to pass. Record versions, units, runtime, peak memory and licensing. Reject invalid netlists and incomplete results. No runtime dependency for the IDE.

## Public alpha

Require M1a, M2, the M3 standalone workflow and M5a on Linux. Run the host-local M1b checks on each supported alpha host. Cross-host comparisons remain a v1.0 gate. Publish source, setup, licenses, notices, dependency inventory, checksums for binaries, known limitations, measured budgets and a tested feature matrix. Require offline clean installation and manual and agent demonstrations. Label experimental hosts. No claims for untested capabilities. Circuit editing, independent bench captures, breakpoint debugging and analog integration can follow.

## M6 · Physical debugging

Start once M5a controls and a suitable device are available. Select one documented board and probe pair with available hardware and redistributable tooling. Demonstrate authorized flash, breakpoint, halt, inspect a known variable, single step, resume and detach on all three hosts. Verify resumed output independently. Keep halted runs separate from timing acceptance. No assumed Uno source debugging.

## Stable v1.0

Require M1b, M2–M6 including both M5 stages, and documented resolution of performance budget misses. Require clean-machine install and offline rerun on each host, reviewed licenses, notices, source obligations, dependency inventory, checksums, signed packages where required, migration fixtures and a published operation-by-operation support matrix. Confirm the complete manual workflow and the restricted agent workflow.

## Later experiments

Each requires its own approval and fixtures. Protocol models depend on M4 and must match known bus captures including a fault. Analog integration requires A1 and M4. Generate netlists from saved circuits and reproduce A1 through GUI and agent tools. Then connect MCU output to an RC model and return threshold crossings to a digital input. Require deterministic event ordering, crossing time within 1% of the analytic result under step refinement and explicit inconclusive results on nonconvergence. ESP32 emulation requires separate per-chip M1b-style peripheral tests and M5b-style bench comparisons. Consider KiCad exchange and a held-out repair benchmark after formats stabilize.
