# Embedded Lab design review

**Recommendation** — Make agent-assisted development the primary product promise. Give an external agent the observations to repair real firmware without guessing, then let users reproduce the same result entirely in the native IDE. Approve only the Linux M1a experiment first.

This records the pre-implementation design and upstream source review. See [M1a results](README.md) for the current toolchain, evidence and remaining backend risk. The initial tree contained two planning files and no implementation, benchmarks or hardware results. Links below describe upstream capabilities. Pin revisions and repeat the checks before adoption. At review time no dependencies or licenses had been adopted.

## 1. Problems with the initial proposal

The strongest use case is debugging a change across firmware, wiring and a bench measurement. A beginner can see why an input floats. A developer can attach a failing trace to a regression. An agent can locate the first bad interval without consuming a waveform as text. The value depends on trustworthy measurements and low setup cost.

- Gate A combined board enumeration, serial ownership and authorized upload before testing the most uncertain dependency. Those features require drivers, device identity and recovery policies even for a user who only needs simulation.
- Gate B combined protocol integration with proving the measurement. A demonstration can blink at the right average rate while missing pulses. A GPIO notification can reflect an input pull-up. Neither answers whether the firmware drove a square wave.
- Gate C left physical board support and emulator coverage insufficiently separated. Gate D delayed simulation time semantics until after the timing demo. Physical debugging had no concrete delivery gate.
- The plan asked for independent checks but left test ownership, truncated traces and the relationship between simulated and flashed bytes unspecified. A hash stored beside a mutable test cannot protect it from an agent with equal write access.
- Three nominal host targets, two early test platforms and unspecified reference machines made release and performance claims difficult to audit. Serial replay stresses the application differently from actual USB traffic.
- Tool reuse reduces engineering cost while importing executable configuration, native dependencies and distribution work. A trusted command name alone provides little protection.

### Competitive position

[Wokwi automation scenarios](https://docs.wokwi.com/wokwi-ci/automation-scenarios) already script inputs and assertions. [Renode testing](https://renode.readthedocs.io/en/latest/introduction/testing.html) already integrates simulator tests with Robot Framework. [PICSimLab](https://github.com/lcgamboa/picsimlab) already combines virtual boards, debugging and multiple simulators. Its modified simavr is a useful Windows portability lead and a warning about fork maintenance. Automated simulation and a graphical breadboard alone offer little differentiation.

Test the combined proposition of a small offline desktop, editor-independent agent access and replayable checks shared with physical instruments. Compare time to first diagnosed fault, false passes, setup bytes and manual interventions on the same supported fixture. Compare desktop overhead with Arduino IDE using the same installed core and separate warm and clean builds. No advantage has been measured yet.

## 2. Important changes and technical basis

### Start with one operation and a durable observation

Use stable Rust for native deployment, typed units and explicit ownership. Keep the first package small. Separate pure trace scoring, orchestration and tool adapters as modules. CLI, GUI and MCP translate requests and render results. A run takes an immutable source snapshot, board identity, protected check and finite limits. Orchestration validates authority, compiles, selects fresh artifacts, executes the model and persists evidence. The evaluator consumes a trace without invoking the compiler or emulator. This permits cheap regression tests and later instrument imports.

Use ordinary sketches initially. Store a versioned JSON run manifest and bounded event data in a private per-run directory. Publish completed results atomically and mark incomplete runs. Record input hashes, loaded address ranges, versions, units, time origin, coverage and truncation. Hash the normalized flash address and byte sequence to compare HEX with ELF while preserving original file hashes. Reject mismatched images. Handle EEPROM and bootloader changes separately. Store relative references, provide explicit export and retention limits, and never silently replace a failed run. Add a small human-editable project description when wiring needs it. Reject newer unsupported schemas without rewriting them.

### Build and emulate

[Arduino CLI](https://github.com/arduino/arduino-cli) gives an existing build path. The [AVR platform recipes](https://github.com/arduino/ArduinoCore-avr/blob/master/platform.txt) invoke external programs. [Sketch profiles](https://docs.arduino.cc/arduino-cli/sketch-project-file/) isolate dependencies but can install missing packages automatically. Start with an explicitly provisioned, controlled configuration, a fixed board and staged sketch without inherited profiles. Preflight dependencies and test with networking denied. Inspect actual invocations and cache paths. A build is code execution even with safe argument quoting.

The [standard AVR pin map](https://github.com/arduino/ArduinoCore-avr/blob/master/variants/standard/pins_arduino.h) identifies D13 as PB5. [simavr GPIO source](https://github.com/buserror/simavr/blob/master/simavr/sim/avr_ioport.c) exposes direction events and raises pin events for several causes, including pull-ups. Prototype a disposable native worker using [simavr](https://github.com/buserror/simavr). Observe initial state, direction and resolved level, coalesce duplicate notifications and timestamp in MCU cycles. Cross-check a direct register fixture against Arduino timing using Timer0. Validate reset state, interrupt handling, timer cadence and sleep before expanding coverage. Pin observation is independent of firmware claims but shares emulator defects. Replay with a separately authored reference calculation and compare to a real instrument later.

A worker contains crashes and simplifies cancellation. Measure its cost and bound its data channel. Test Windows build and runtime first in M1b, including loader dependencies. Examine the [PICSimLab fork](https://github.com/lcgamboa/simavr) if upstream fails. Require a documented patch and update path. Do not commit to maintaining a private fork just to meet a deadline.

### Circuit semantics

Encode board revision, part instance, pin and net identity separately from coordinates. Derive connectivity from explicit endpoints. Distinguish pin drive, resolved net state and instrument sample. Start with strong low/high, high impedance, weak pulls and unknown/conflict. Resolve simultaneous drives together, propagate changes until stable and bound zero-time iterations. Report conflicts with participating pins. A floating input remains unknown unless modeled. Stop dependent checks if the backend forces an arbitrary binary value. Test deterministic tie handling and time conversion before introducing a second clock.

Validate known wiring and ratings statically. Mark missing data and runtime-dependent direction explicitly. Use a narrowly defined LED and series resistor topology for qualitative indication only. No inferred current, thermal or safety guarantee. Begin analog work with exported batch netlists. The [ngspice shared interface](https://ngspice.sourceforge.io/shared.html) provides callbacks, leaving threshold crossings, feedback timing, rejected solver steps and state synchronization to the integration. Require convergence and accuracy evidence before closing that loop.

### Agent autonomy and physical access

**M2 decision, 2026-12-12.** [Measured repair and integration policy](M2.md) cover the Linux stdio implementation. A small tools-only adapter uses existing Rust dependencies and shares the session with the CLI. The official client owns any provider account. Keep direct connectors disabled. Reevaluate the SDK if protocol scope grows.

**M2b provider decision, 2026-12-21.** At the user's direction the desktop assistant panel becomes multi-provider, without bundled client binaries or OAuth. All backends share one prompt, the `reply.json` schema and the existing review, undo and build approval. Enabled: the official Codex CLI and local model servers on 127.0.0.1 only, Ollama through its native [chat API](https://docs.ollama.com/api/tags) with [structured outputs](https://docs.ollama.com/capabilities/structured-outputs) and LM Studio through its [OpenAI-compatible API](https://lmstudio.ai/docs/developer/openai-compat/structured-output), checked on 2026-12-21. A dependency-free loopback HTTP client connects to fixed default ports. Model lists are read only when a local backend is selected or first shown, or on explicit refresh. Ollama cloud and remote models and embedding models are excluded. The MCP bridge to the running GUI is recorded separately below.

**M2b API key decision, 2026-12-21.** Direct API keys are enabled for Anthropic Messages, OpenAI Chat Completions and OpenRouter, each at one fixed HTTPS host with structured JSON-schema output. Keys are user-created API keys only, never subscription or client credentials. They are held in memory, or on explicit opt-in written unencrypted with mode 0600 to the private sketchbook, and are excluded from preferences, exports and logs. Model lists are read only when a key exists and the service is selected, first shown or refreshed. Anthropic requests opt into server-side refusal fallbacks for the models that support them. The official Anthropic Rust SDK was not adopted: it requires Rust 1.94.1 and an async runtime, above the 1.89 MSRV. Requests use the existing blocking HTTP client.

TLS dependencies, all from crates.io and maintained by the rustls project unless noted: rustls 0.23.49 (Apache-2.0, ISC or MIT) with the ring backend, rustls-webpki 0.103.17 (ISC), rustls-pki-types 1.16.0 (MIT or Apache-2.0), rustls-native-certs 0.8.5 (Apache-2.0, ISC or MIT) and openssl-probe 0.2.2 (MIT or Apache-2.0) for Linux certificate paths. ring 0.17.14 was already locked. zeroize 1.9.2 (RustCrypto, Apache-2.0 or MIT) wipes secrets; subtle 2.6.1 (dalek-cryptography, BSD-3-Clause) is a rustls dependency. Linux needs only a system CA bundle at runtime and no native build beyond ring's existing C and assembly. macOS and Windows certificate crates are locked but unqualified. Redistribution must carry these licence notices. The ring provider is deprecated upstream for lacking post-quantum key exchange; aws-lc-rs was deferred because it needs CMake and a C toolchain.

**M2b command-line agent decision, 2026-12-21.** Codex, Claude Code and OpenCode are offered when their distribution package binary exists at one fixed, root-owned path; there is no `PATH` search, wrapper script or background detection. Each runs with a cleared environment in a private directory, its own process group and a Landlock rule allowing execution of the binary and its root-owned ELF loader only. Restriction flags were checked against the installed help of Claude Code 2.1.353 and OpenCode 2.6.4. Anthropic's [legal and compliance page](https://code.claude.com/docs/en/legal-and-compliance), read on 2026-12-21, says third-party developers may not "route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users", while developers "should use API key authentication". Because launching a signed-in subscription client from SiFlux is not clearly the end-user carve-out, SiFlux disables that uncertain path: Claude Code runs only when it reports API-key billing. OpenCode loads the user's own global configuration, providers and plugins and keeps archived sessions; its tools are denied by a private agent and by Landlock, and `claude-code/` routes are hidden. No dependency was added.

**M2b MCP bridge decision, 2026-12-21.** At the user's direction external MCP clients may work with the open project. AGENTS.md denies listeners by default, so the bridge is off until the user enables it in Preferences, and it stops when AI features are disabled. The window listens only on a Unix socket with mode 0600 in a mode 0700 directory under `$XDG_RUNTIME_DIR`, checks the peer user with `SO_PEERCRED`, accepts two connections and bounds every message. There is no network listener. The `siflux mcp` stdio process owns no data and forwards three tools. Each connection needs approval in the window before it can read the project, and that approval is tied to the project name. Proposals reuse the existing manual review: no actions, revision checks, explicit acceptance and undo. No tool builds, runs, uploads, opens ports or touches files outside the project. Client names are self-reported and labelled as such. The client and its provider handle sign-in and receive approved project data under their own terms; SiFlux handles no client credentials. No dependency was added.

Use [MCP stdio](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) with the [Rust SDK](https://github.com/modelcontextprotocol/rust-sdk) evaluated as an optional frontend. Keep its async dependencies out of the base CLI where feasible. Return a run ID, capability limits, verdict, first failure and bounded evidence pages. Provide advisory cancellation with a terminal state. A disconnected client must release resources safely. Require revision checks for graph edits. Avoid an additional agent session protocol until a user needs embedded chat.

Separate discovery of installed capabilities from active device probing. Use a trusted launcher to grant a workspace, allowed operations, protected test and finite budget. Restrict agent edits to authorized source and, from M4, validated graph changes. Run untrusted builds only in an independently enforced environment with limited filesystem, network and device access. Otherwise decline them. An external agent with unrestricted shell access can bypass tool policy. Document that deployment as cooperative only. For adversarial verification use an isolated evaluator and separately controlled results. Digests establish identity given a trusted reference, never authorship.

Use a per-device cross-process lease plus native exclusive access where available. Bind a single-use grant to the selected device, action and image. Recheck after re-enumeration. A path or USB vendor/product pair alone cannot distinguish two identical boards. Where identity is ambiguous require operator intervention. Coordinate with the uploader during handoff and deny operation if selection cannot be guaranteed. Opening serial may reset a board. An interrupted flash needs an explicit recovery decision. Log the decision and outcome without storing reusable credentials.

Evaluate [serialport-rs](https://github.com/serialport/serialport-rs) with bounded blocking reads in a dedicated worker. Its usual Linux enumeration depends on libudev. Test installation, permissions, hotplug and control-line behaviour per host. Start measurement with import of a known logic analyzer capture including sampling metadata. Later automate acquisition. For physical stepping evaluate [probe-rs](https://github.com/probe-rs/probe-rs) on a supported board and probe. Verify the exact pair before selection. A debugger stop changes time and can invalidate a timing test.

### Native footprint and distribution

**M3 experiment, 2026-12-12 (historical).** The removed Qt Widgets prototype linked a Rust static library only in the desktop target. Qt was installed and the planned eframe sources were unavailable offline. Keeping the same scorer and execution code allowed a real two-file Arduino build while leaving the renderer choice open. Qt has since been removed; Rust is the sole desktop frontend and authoritative desktop application. Test theme plugins as well as the renderer when measuring memory.

Benchmark [egui/eframe](https://github.com/emilk/egui) with minimal native features, comparing glow and wgpu for startup, driver coverage, accessibility and packaging. Prefer event-driven redraw, visible-range trace rendering and bounded decimation preserving extrema. Score full observations independently of display sampling. Test low-end graphics, mixed DPI and keyboard-only use before locking the toolkit. Keep SDK storage and child processes visible in cost comparisons.

Both Arduino CLI and simavr identify GPL-3.0 at repository level. Review headers, selected revisions, dependencies, firmware libraries, examples, models and art separately. A GPLv3-compatible application is the simplest candidate if integrating GPL code. Keep the public license decision with the owner. Document linking, communication and distribution together. A subprocess boundary alone cannot settle licensing. Prefer user-provisioned tools initially. Before distributing any binaries review corresponding source, notices and build instructions for the actual package. Pin dependencies, monitor advisories and rerun compatibility fixtures on upgrades.

## 3. Alternatives declined or deferred

| Option | Decision and reason to revisit |
| --- | --- |
| Extend PICSimLab directly | Investigate its backend patches first. Taking on its full UI and simulator matrix would obscure the headless evidence experiment. Reconsider if it can expose the required observations cheaply. |
| [AVR8js](https://github.com/wokwi/avr8js) as primary engine | MIT licensing is attractive. A JavaScript runtime adds deployment and timing integration work. Keep as an optional comparison oracle if native AVR portability fails. |
| Renode or [Espressif QEMU](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/tools/qemu.html) everywhere | Use per target. Espressif documents selected peripherals and host binaries. Neither establishes Uno fidelity or support for an arbitrary ESP32 variant. |
| Persistent daemon, plugin ABI, database and universal hardware trait | No measured startup or concurrency need yet. Revisit a broker if multiple clients cannot safely coordinate device access. |
| Full SPICE co-simulation first | Adds solver synchronization before there is a validated digital path. Start with independent analog cases. |
| Browser shell, bundled SDKs or mandatory model | Conflicts with deployment constraints. Native UI and optional external tools preserve offline use and smaller installs. |

## 4. Unresolved questions and risks

- **Highest risk** — Can a maintainable AVR build produce identical edge traces across hosts? If Windows needs extensive patches, compare another native backend or an optional external engine before claiming Windows support.
- **Owner decision** — Which license and distribution model are acceptable? Resolve before combining code. No license file is proposed here.
- **Measurement** — Which reference computers, board revisions, probes and instruments are available? Record them before applying budgets. Determine whether oscillator error and instrument uncertainty fit the chosen bounds.
- **Trust** — Can the intended agent host restrict shell access and protect the evaluator? Until demonstrated, limit claims to cooperative operation on trusted projects.
- **Feasibility** — Three packaging pipelines, device access and solver validation are separate maintenance costs. Estimate effort after measuring M1 setup and portability work. If resources are limited, narrow the supported board matrix and publish partial host results explicitly.

## 5. Reconsidered priorities and development order

1. **AI-first development.** Verification gives agents feedback for deciding what to change. M1a tests whether a report identifies the problem. M2 tests whether a real agent can act on it. M4 extends the loop to wiring. Measure successful repairs, tool calls, elapsed time and human interventions against the same tasks with ordinary editor tools. One successful run demonstrates feasibility only.
2. **Early physical ESP32.** Reuse the Arduino build adapter with a pinned [Espressif Arduino core](https://docs.espressif.com/projects/arduino-esp32/en/latest/installing.html). [Espressif flash documentation](https://docs.espressif.com/projects/esptool/en/latest/esp32/esptool/basic-commands.html) shows that bootloader, partition table and application can occupy separate regions. Approving only the application hash leaves consequential writes unchecked. Test the actual board recipe and full manifest. Defer variant families, ESP-IDF and ESP32 simulation until each has its own evidence.
3. **Split feasibility from portability.** Linux proves the observation path cheaply. Start Windows and macOS qualification immediately afterward to expose native build and lifecycle issues before interfaces harden. Keep three-host evidence mandatory for stable support.
4. **Stage security by exposure.** Trusted local work runs explicitly selected fixtures under the user's account. Keep limits, path checks and process cleanup from day one. Restricted agent sessions add scoped authority, protected checks, bounded edits and cancellation before the first tool call. Only allow preauthorized trusted inputs in this mode. Unknown code requires tested OS isolation, which can wait while such work is refused. Hardware consent, identity and exclusive access apply even to trusted users. Never expose devices to an isolated build.
5. **Release in stages.** A Linux alpha lets users test agent repair and everyday sketch work while probe support matures. Keep breakpoint debugging in v1.0 because it is a distinct product objective. Require licensing, honest capability reporting and device safeguards at both releases.
6. **Analog and mixed signals.** A tiny batch solver experiment can expose accuracy, packaging and resource risks without waiting for a circuit editor. It cannot establish coupled timing fidelity. Preserve closed-loop simulation as a long-term requirement with its own numerical tests.
7. **Parallel work.** After M1a prioritize M2 alongside M1b and physical board work. The editor, pure graph tests and A1 can proceed independently with separate approval. Share real fixture reports and the existing build path. Assign one owner to each shared format and test existing consumers before changing it. Defer generic device interfaces and plugin APIs until concrete implementations need them.
8. **Standalone usability.** Require a complete offline edit, diagnose, upload and monitor exercise for alpha. Compare it with Arduino IDE using the same sketch and installed tools. Record setup friction and recovery from a compile error alongside resource measurements. Defer a full language server until editing tests identify a need.

## 6. First implementation decision

The exact task is [M1a in ROADMAP.md](ROADMAP.md#m1a--first-implementation-task-linux-x86-64-only). On Linux compile two trusted Uno sketches offline and observe D13 direction and edges for four virtual seconds. Score complete periods after 0.5 s against 495–505 ms and 49–51% duty. Require a 2 Hz pass and a 1 Hz failure despite deceptive UART output. Hand-check both traces and save compact machine-readable results with provenance. Missing evidence cannot pass.

Stop after the two-case demonstration, tests and reproduction notes, or document the blocker. M1b retains negative fixtures, independent replay, repeated runs, process failure tests and cross-host comparisons. The owner approved M1a first, then [M1b](M1B.md). The [first experiment](README.md#what-was-checked) uses direct register sketches and avr-libc delays. The user supplied a verified upstream simavr 1.7 archive. The native observer reproduced both verdicts and all interval lengths. The temporary interpreter was retired after [explaining the UART startup difference](README.md#why-the-1-hz-startup-moved).

### Linux AVR application uploader candidate

The [Arduino AVR 1.8.8 recipe](https://github.com/arduino/ArduinoCore-avr/blob/1.8.8/platform.txt)
and installed board definitions specify the Uno and Mega 2560 protocols.
Arduino packages [AVRDUDE](https://github.com/avrdudes/avrdude) separately.
The installed Arduino package index lists
[8.0.0-arduino1 for Linux x86-64](https://downloads.arduino.cc/tools/avrdude_8.0-arduino.1_Linux_64bit.tar.gz)
with archive SHA-256 `1d2edadb07e070fcd016e8c802e961e30bfa606c2db63625c930526e7044aaa6`.
The [adapter](src/desktop/ports/upload/avrdude.rs) pins the observed local
executable and configuration hashes. Both matched the official archive. The installed help confirmed
the configuration, erase and verification options. The executable declares
glibc, libm, libpthread and the x86-64 dynamic loader. Review Arduino patch
changes and rerun compatibility tests before updating these pins.

The [upstream source](https://github.com/avrdudes/avrdude/blob/v8.0/src/main.c)
carries GPL-2.0-or-later terms. The [update implementation](https://github.com/avrdudes/avrdude/blob/v8.0/src/update.c)
reports comparison counts. No binaries are bundled or linked. Review the
exact fork, embedded libraries, notices, license copies and corresponding
source obligations before redistribution. Fixture tests use an approved
stand-in executable. A path-only serial argument cannot guarantee exclusive
access across re-enumeration. The Linux desktop instead holds the tty under a device
lease and TIOCEXCL, with a separate [PTY relay](src/desktop/ports/upload/serial.rs).
Only the relay performs the reset pulse. The tool receives `-xnoautoreset`.
Explicit operator authorization remains mandatory. Close other serial tools
first because existing descriptors are unaffected by TIOCEXCL.
