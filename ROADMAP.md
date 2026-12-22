# Delivery gates

**Linux desktop development targets [Rust](rust-ui/README.md).** `rust-ui/` is the sole desktop frontend and the authoritative desktop application; the shared engine remains Rust. The former Qt prototype has been removed and Qt is unsupported with no frontend, dependency, fallback or development target. Its [comparison](rust-ui/COMPARISON.md) and earlier milestone results are historical provenance only. Assess M2b, M3 and M4 against the Rust desktop and shared engine. All three gates remain open. All future desktop, circuit, routing, accessibility and performance work targets Rust only.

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

**Open · Linux first.** The Rust [assistant panel](M3.md#assistant-panel) supports Agent and Chat only modes through ten backends: the Codex, Claude Code, Antigravity and OpenCode CLIs, Ollama and LM Studio on this machine, and Anthropic, OpenAI, Gemini and OpenRouter with a user API key. An opt-in [MCP bridge](rust-ui/README.md#mcp-bridge) lets external clients read the open project after approval and send proposals to the same review. All backends share one prompt, reply schema and review. Scripted Linux tests cover progress, cancellation, commentary filtering, model and reasoning selection, Turbo repair requests, stale edits, build approval, source and [on-canvas wiring review](M3.md#review-a-circuit-change), project instructions and [read-only wiring, build, simulation and UART context](rust-ui/README.md#assistant-panel). Scripted replies and restricted CLI startup passed on Linux x86-64, and the [offline project reply review](M3.md#review-an-assistant-edit) covers rejection, acceptance, stale revisions and undo. Saved chat sessions, a manual attachment picker, separate current-view context selection and selected-range one-edit actions from the removed Qt prototype are Rust gaps. Signed-in Codex replies, live account quotas and the repair exercise remain open. The [verification status](rust-ui/README.md#verification-status) lists what each backend has passed: scripted tests for all, restricted startup for the CLIs, verified TLS for the API services and stdio startup for the bridge. No live model reply through Claude Code, OpenCode, a local server or an API key, and no Claude Desktop or Cursor session, has been recorded yet. Let users connect an external agent, share selected context, review proposed changes and reproduce the agent’s results. Keep the editor usable offline with no agent running.

- Show connection state, available agents and model selection where supported. External MCP clients can read the open project after approval and send changes for review through the opt-in [MCP bridge](rust-ui/README.md#mcp-bridge). The panel supports [command-line agents](rust-ui/README.md#command-line-agents) (Codex, Claude Code and OpenCode, each with the user's own sign-in in the official client), [local model servers](rust-ui/README.md#local-model-servers) and [API key services](rust-ui/README.md#api-key-services) under the [M2b provider decision](REVIEW.md#agent-autonomy-and-physical-access). The [M2 tools](M2.md) expose local operations over MCP stdio. Embedded chat requires a separately verified client interface. Keep sign-in in official clients. Verify official APIs, terms and policies before enabling each further integration.
- Preview exactly which sketch files, circuit nets, diagnostics and trace excerpts will be shared. Require user approval before sharing. Exclude credentials, host paths and unrelated files.
- Show code diffs and [M4 wiring changes](M4.md) against a specific revision. Let users accept or reject proposals. Reject stale edits and enforce existing tool permissions and build budgets independently of chat. Keep physical operations disabled.
- Stream activity, errors and simulation results with links to measured evidence. Distinguish agent explanations from check verdicts. Bound session history, flag truncation and support cancellation and disconnect.

**Acceptance.** First exercise the sidebar offline with a scripted client. Test rejected context sharing, stale and declined changes, missing clients, cancellation, disconnect and history limits. Then demonstrate one supported external agent repairing the M2 fixture within the original budget. Reproduce the result manually with the unchanged check. Verify wiring preview, rejection and approved edits on the M4 button fixture. Record client and model versions, unsupported capabilities and remaining isolation limits separately from mock results.

## M3 · Native desktop and resource gate

**Passed on Linux Wayland x86-64 · 2026-12-20.** The [Rust desktop](M3.md) is the sole frontend. Rust work covers the offline editor, Uno build, simulation, diagnostics, cancellation, UART replay and [live simulated UART0 output](M4.md#live-serial-monitor) on Linux x86-64. Linux headless tests, a [live Hyprland Wayland pass](rust-ui/PERFORMANCE.md#live-hyprland-desktop-sample), and [M3 Linux resource and workflow checks](rust-ui/PERFORMANCE.md#m3-linux-resource-and-workflow-checks--20-december-2026) passed on Intel UHD: 52.32 ms warm launch median (30 runs, target <500 ms), 0.067% idle CPU over 60 s, 30.1 MiB idle private memory (within the <40 MB GOAL.txt budget; 105.8 MiB RSS, 44.6 MiB PSS), flat 5-repetition memory plateau (+28 KiB over reps 2–5), byte-identical HEX vs standalone `arduino-cli`, 60 s 1 MB/s serial replay with bounded 1 MiB ring and visible omissions, Wayland `app_id = "siflux"`, clipboard paste, undo, search, diagnostics, crash draft recovery, and 2× scaling. [Historical Qt measurements](M3.md#resource-investigation) and the earlier comparison remain provenance only and do not count as Rust coverage. Standalone X11/Xorg, Windows and macOS are deferred. M5a controls must pass before enabling physical access.

Start the editor independently. Use M1a for traces and M5a for devices. Without AI or an external editor, create and reopen a multi-file sketch, edit with highlighting, search and undo, select board and port, build, jump from a diagnostic to source, fix, cancel, upload and monitor serial at selectable baud. Test unsaved-change recovery. Inspect a trace and locate a failed interval. Verify keyboard navigation, scaling, IME input, clipboard and error recovery on Wayland, X11, Windows and macOS. No idle simulator or compiler.

- Compare minimal eframe renderers on named machines. Record CPU, RAM, GPU, driver, display scale, OS and build flags. Measure launch to first interactive frame for 30 warm starts. Apply GOAL.txt budgets to warm median, stripped app bytes and median idle private memory after 60 s. Report RSS, PSS, p95, platform memory definitions, total installation and peak process tree separately.
- Target under 1% of one core over 60 s idle. Replay 1 MB/s for 60 s with a bounded ring and visible loss counts. Verify memory plateaus over five repetitions. Compare equivalent compile workloads with standalone Arduino CLI. Investigate missed budgets before adding features.

## M4 · Digital circuit workspace

**Open · 2026-12-13.** The [Uno button kit](M4.md) remains a fixture for tests, the CLI and local MCP on Linux x86-64; the Rust desktop does not create it. The Rust desktop supports [custom wiring plans](M4.md#create-a-custom-circuit) with static checks, [independent digital contacts and LEDs](M4.md#multiple-controls) on validated custom nets, reviewed Codex proposals for custom plans and [live simulated serial input](M4.md#live-serial-monitor). Local MCP wiring edits and automatic circuit scoring remain limited to the button kit. Rust headless tests cover the [RGB reference routes and populated circuit check](rust-ui/COMPARISON.md#populated-circuit-check), all fourteen library parts, live controls, analog solving, wiring review, group editing and routing regressions. Historical Qt checks and the deterministic instruction-level contact trace remain provenance only; the three-input, three-LED live fixture has not been repeated in the Rust native UI, and automatic scoring/renderer budget qualification remains open. Native display and cross-host measurements, other injection schedules and the M3 resource decision remain open.

Start graph tests independently. Integrate simulation after M1a, agent edits after M2 and canvas after M3. Add versioned parts, pins, nets and separate layout. Build a button-input and resistor/LED-output example visually and through validated agent edits. Save, reopen and reorder files without changing connectivity or results. Reject stale edits. Undo restores the original graph.

- Test floating inputs, incompatible known voltage domains, driver conflicts, missing pins and zero-time oscillation. Simultaneous events produce identical traces regardless of file order. Inject a timed button sequence and verify the resulting output through the net. Label LED indication qualitative.
- Benchmark continuous pan and zoom for 30 s at 1080p with 100 parts and 200 wires. Target p95 frame work time at most 16.7 ms on each reference host. Repeat during trace ingestion.

## M5a · Early physical Uno and ESP32

**Open.** Linux desktop builds prepare classic serial-bootloader AVR
application manifests and four-region ESP32 manifests for bootloader,
partition table, OTA data and application. Passive discovery found one
operator-connected USB serial bridge (`1a86:7523`, `ch341`, no reported
serial). This establishes neither MCU identity nor upload support. The
desktop engine has fixture-tested single-use approval and per-connection
advisory locking. The [AVRDUDE adapter](src/desktop/ports/upload/avrdude.rs)
has passed fake-process tests for representative classic AVR profiles; the
[esptool adapter](src/desktop/ports/upload/esptool.rs) has passed
fake-process tests for argument staging, four-region verification reporting
and failure paths. Run `cargo test --all-features --locked --offline` for
firmware, discovery, denial, uploader and replay tests. The [Linux upload
dialog](rust-ui/src/upload.rs) supports port selection, one-time review,
cancellation and status reporting. Headless widget tests cover the controls.
The pinned AVRDUDE 8.0.0-arduino1 wrote and verified two synthetic bytes on an
emulated Wiring target through the Linux PTY relay. The pinned esptool 5.3.1
verified four regions on one classic ESP32 below. The Linux operator path uses one
exclusive descriptor and a single-use grant. The [Mega bench sketch](fixtures/mega-upload.ino)
requests D13 at 2 Hz and emits a marker at 115200 baud. Mega 2560 is additional
coverage. Physical Uno and exact ESP32 board revision remain open.
One ESP32 passed idle unplug recovery below.

**First Mega upload · 2026-12-19, Linux x86-64.** The operator identified a
Mega 2560 with a CH341 bridge at USB 3-2 and confirmed one reset, write,
verification and three-second marker check. A temporary local driver used
the same Rust desktop engine as the UI, with no persistent hardware CLI.
Run `desktop-aeb6be960423f553beb60d8201b4a2c0` used Arduino AVR 1.8.8,
`arduino:avr:mega:cpu=atmega2560`, Wiring at 115200 baud and no chip erase.
AVRDUDE reported 2,700 verified application bytes in [0, 2700), with the
last affected page ending at 2816 exclusive. The same open descriptor
received `SiFlux Mega 2560 D13 v1` before release. This checks serial
communication only. No independent flash readback, D13 measurement, light
observation, exact PCB revision or live GUI exercise was recorded.

- Source SHA-256 `7661c1299b249b0a5fdeab35d6c1e2b26bef60ec0c1615d7ee1893b60166f140`
- HEX SHA-256 `051489b6af691f599d12d126e7a2d07ce3f9c8eb4535461020b8fba81b82ffc5`
- Flash SHA-256 `9a9810431dd67e9264394e03d6cab0a605fccf4d4e1a6ee8959004b9c4e28e1e`

**First verified ESP32 upload · 2026-12-20, Linux x86-64.** A temporary
local driver exercised the Rust engine with the [UART fixture](fixtures/esp32-upload.ino),
Arduino-ESP32 3.3.12, `esp32:esp32:esp32` and esptool 5.3.1 at 115200 baud.
USB 3-2 had a CP2102 (10c4:ea60, cp210x), ESP32-D0WD-V3 revision v3.1
and 4 MB flash. Initial auto-detection warned about a 15.55 MHz estimate.
Explicit ESP32 checks reported 40 MHz and the ROM calibration estimate
was 39.63 MHz. The initial discrepancy remains unexplained.

Run `desktop-1a0984a4b3a1403d8cd80e316c7305ba` stopped with EAGAIN
during upload. Its write state is uncertain. After fixing partial writes
in the relay and reidentifying the device, run
`desktop-f6a9e6ab6d90b23fd7336bd5c12fb378` reported four verified
regions (305,248 bytes total, no full chip erase). The same descriptor
received `SiFlux ESP32 serial v1` within three seconds of reset.
This covers communication only. Exact PCB revision, independent readback,
and electrical timing remain unverified. The later GUI run below covers handoff.

| Input or flash offset | SHA-256 |
|---|---|
| Source | `3bb4a497ad3da866df17fa8b1a00c99c6b86d7e407ed9b90ae9bfc35697ecee7` |
| Bootloader 0x1000 | `47bbbfca119fe87190f63a67af9d85adff6433bcf3812ec92a9b9c9416a53ad1` |
| Partitions 0x8000 | `148b959cbff1c38aa8e1d5c0ba9d612c54997b945e56a63f41223eef650653a1` |
| OTA 0xe000 | `f94c5d786a7a8fab06ac5d10e33bf37711a6697636dc037559ea19cc410a17f0` |
| Application 0x10000 | `8e44150845baff43b4900076be1755ca63401387e99cd4410578604f81b10285` |

**Read-only GUI monitor · 2026-12-20, Linux x86-64.** The Rust release
build ran in a private headless Sway session with the physical CP2102
above. Tools → Connect serial monitor → 115200 baud → Monitor → Connect
with TX off displayed repeated `SiFlux ESP32 serial v1` lines. The live
counter rose from 363,048 to 363,528 bytes over approximately ten seconds.
See the receive burst investigation below. Only the increase
was used to check ongoing reception. Disconnect showed a user disconnect
and released the tty. This covers read-only reception and manual release.
The later unplug test below covers recovery.

**Bidirectional GUI monitor · 2026-12-20, Linux x86-64.** On the same
CP2102 and ESP32, a temporary driver used the desktop engine to upload the
[echo sketch](fixtures/esp32-echo.ino) with the same core, profile, esptool
and three non-application regions as above. Run
`desktop-f0a0f4e56c869a4241e7073e75b6b8a4` reported all four regions
verified (305,696 bytes). Source SHA-256
`b9c0245e82c1d977de83d04a2bb01606a01e82aaed88f7745969b476ad7213e8`,
application SHA-256
`26a1fb5c2dbdf85cf022349f81102bbd0d8ecd51a1362093fb6e5603c19aa910`
at 0x10000 (269,440 bytes).

The Rust release GUI under private headless Sway opened a separate
115200 baud 8N1 session with TX enabled. It displayed the echo v1 banner.
The Send button and Enter both worked. The following requests produced
three numbered replies in order with zero reported omissions.

| GUI sends in order | Displayed reply |
|---|---|
| `ping-6273` + LF | `ESP32 #1 [9] ping-6273` |
| `part-one/` without ending, then `part-two` + CRLF | `ESP32 #2 [17] part-one/part-two` |
| `café-42` + CR, then `tail` + LF | `ESP32 #3 [13] café-42tail` |

The last count includes the embedded CR, which the display hides. Neither
partial message produced a reply before LF. Disconnect disabled sending
and released the tty. This checks application-level exchange only.

**GUI monitor-to-upload handoff · 2026-12-20, Linux x86-64.** The Rust
release GUI in private headless Sway received `ESP32 #4 [12] handoff-8317`
on the same ESP32 at USB 3-2. Upload released the read/write monitor before
the build prompt. The tty was free during review. Build once compiled the
[UART fixture](fixtures/esp32-upload.ino) for `esp32:esp32:esp32` with
Arduino-ESP32 3.3.12. Run `desktop-ce997dead274811005c2476c9f3ec90f`
used the same source and three non-application hashes as the first verified
ESP32 upload. Application SHA-256 at 0x10000 was
`06908f17cf67b87702c883ea8f247ecfe58acee692b0cb6346e509150750f964`.
After separate approval, esptool 5.3.1 used the relay and the GUI reported
305,248 verified bytes. The port was free after upload. Fresh read-only
confirmation at 115200 baud displayed repeated `SiFlux ESP32 serial v1`.
The counter grew by 240 bytes in about five seconds. Its initial total
of 137,376 bytes prompted the investigation below. Cancelling at the build prompt or
the cached-image port picker left the monitor disconnected. No automatic
reopen or second write occurred.

**GUI unplug recovery · 2026-12-20, Linux x86-64.** In private headless
Sway, the release GUI monitored the same CP2102 at 115200 baud 8N1,
read-only. With the UART marker running, physical removal produced
`Disconnected` and `Serial connection closed`. After fresh confirmation,
the marker returned and the counter rose from 136 to 304 bytes.

For a silent UART, GUI run `desktop-db5e2bf40ca49e150dd14583bebc3104`
used the echo source, profile, tools and non-application regions above.
Application SHA-256 at 0x10000 was
`43f181a82ed9a11b32df038ccdcd365830c1b30d4e553ed84a39a84a8dbe2095`.
The uploader verified 305,696 bytes. The first private compositor exited
before removal. After restarting and rechecking the device, the read-only
monitor stayed at zero bytes and detected physical removal while silent.

In both cycles the GUI released the tty and sysfs handles. Linux reused
`/dev/ttyUSB0` at USB 3-2 with new sysfs identities, matching CP2102
IDs and serial 0001. The GUI stayed disconnected and the tty remained
free until fresh confirmation. After the silent cycle, enabling TX and
sending with LF produced `ESP32 #1 [11] ecover-4829` with zero reported
omissions. Keyboard automation attempted `recover-4829`. Repeating the same
automation in a fresh session showed `ecover-4829` in the input field
before sending. With a delay before typing, the field showed
`recover-4829` and Send returned `ESP32 #2 [12] recover-4829` with zero
reported omissions. Manual disconnect released the port. No removal during flash or latency bound was tested.

**Serial receive burst · 2026-12-20, Linux x86-64, 7.3.8-4-omarchy.**
On the same CP2102 at USB 3-2, Rust release GUI uploads used the same
ESP32 profile, core, esptool and non-application regions as above.
The marker source was unchanged. Both uploads reported verification.

| Desktop run | Verified bytes | Application SHA-256 at 0x10000 |
|---|---:|---|
| `desktop-2949ce698281152f7ad337dd6f33d17a` | 305,248 | `e77a0d65a3678b7b487cd3202d51b7a225c49ad4e43f10f038dc7ade3d400a93` |
| `desktop-c44b08e1a67ff3e16ef1e29369408ecd` | 305,360 | `ed6913954765245d144de8c863ec62eb6c6954d97857e1e5b7d25b0fb4182065` |

The marker GUI reached 297,456 bytes within about five seconds.
The monitor thread's Linux `rchar` was 297,798 near that sample,
including metadata reads. For the second upload the
[sequence sketch](fixtures/esp32-sequence.ino) (source SHA-256
`8f5a2bd46edf76f0df28b7458d4917018d4f29a75d323f882a19236dfa991138`)
added a hex sequence and decimal device milliseconds to distinguish
records at the same requested cadence and size.

A temporary read-only engine client opened about 11 seconds after upload
at 115200 baud 8N1. In five seconds, 66 successful tty reads returned
222,648 bytes, all 9,277 complete records, with only 12 distinct pairs.
`00000016 0000011028` occurred 3,816 times and `00000017 0000011528`
5,451 times. One record paired 16 hex with 11,528 ms and sequence 18 hex
was absent. The first empty read came after 216 bytes, before the large
burst. Discarding just the initial queue would miss it. Later reads
returned 24 bytes about every 500 ms. This reproduces repetition before
GUI accounting. It does not isolate the bridge, driver or another part
of the path. No independent UART capture was taken.

The updated GUI in private headless Sway warned at 396,336 bytes and
retained the warning after disconnect. See the
[desktop instructions](rust-ui/README.md#serial-receive-bursts) for
thresholds and reproduction. Raw totals cannot establish distinct
messages, timing or loss on the wire.

**CP2102 receive path · 2026-12-20, Linux x86-64.** Same USB 3-2
connection, kernel and sequence image as above. A temporary engine
client compared read-only 115200 baud 8N1 reads with the change in
`/sys/bus/usb/devices/3-2/urbnum` from before open until just before
close. This device-wide [USB request counter](https://github.com/torvalds/linux/blob/master/drivers/usb/core/hcd.c)
includes setup traffic. It cannot identify payloads or direction.

| Four-second read | USB requests | tty bytes | Complete records | Distinct pairs |
|---|---:|---:|---:|---:|
| Standard open | 10,292 | 246,816 | 10,284 | 10 |
| Standard open, no burst, 24 leading NULs | 20 | 288 | 11 | 11 |
| Standard open | 13,650 | 327,408 | 13,642 | 10 |
| Already raw, redundant settings call skipped | 5,394 | 129,264 | 5,386 | 11 |

In the last session an instrumented client compared termios flags,
control characters and speeds, waited 20 ms and found 4,032 queued
bytes with FIONREAD before reading or changing settings. Skipping
tcsetattr did not prevent repetition. The upstream [cp210x open path](https://github.com/torvalds/linux/blob/master/drivers/usb/serial/cp210x.c)
enables the UART and starts USB reads during open. The correlation
narrows the fault to the USB path or earlier. No privileged USB payload
capture or independent UART trace was available to isolate the cause.

**Request-driven capture.** A GUI build ended with the private compositor
before upload. A fresh engine run `desktop-252c5bea71418184674e4e16612184bb`
uploaded the [capture sketch](fixtures/esp32-capture.ino) with the same
profile, core, uploader and non-application regions. Source SHA-256
`55acc50a6ffd40d7578633b343d54271d621419efe8640a1c6ac0169db5ad847`,
application SHA-256 at 0x10000
`6f944f6cd2952a2cc8324f6058be23e20f3016e6061a924547403183b46ca11b`.
The tool verified 305,408 bytes.

The first monitor stopped before TX after 464,679 bytes in two seconds.
A separate four-second read-only session received 932,825 bytes with
repeating `5b4\r\n` at both ends, consistent with a boot message tail.
In a fresh session the client verified the initial repeating fragment
and sent one `G` byte. Another 4,350 bytes preceded the first `SF`
record. Capture 1 then matched all 216 expected bytes. Three subsequent
sessions started quiet and returned 216 bytes each. Engine captures 2
and 4 matched byte for byte, including the intentional duplicate.
The release GUI under private headless Sway showed capture 3 ending at
index 7 with zero omissions. Clipboard retrieval failed, so only the
count and visible tail were checked in that session.

[Request-driven capture instructions](rust-ui/README.md#request-driven-esp32-capture)
apply only to cooperating firmware. A quiet sketch alone did not prevent
the initial burst. No automatic TX, flushing or deduplication was added.

**Physical serial stress · 2026-12-20, Linux x86-64.** The same
ESP32 on USB 3-2 returned to the [echo sketch](fixtures/esp32-echo.ino).
Engine run `desktop-128d788f3f4284c38768427316a51b7d` used the echo
source hash, profile, tools and three non-application hashes above.
Application SHA-256 at 0x10000 was
`c2b0f6394d7bca39100c1c306a2855478316c0980ae21eecbc084e8397977121`.
Esptool verified 305,696 bytes. Both monitor sessions used TX at
115200 baud 8N1 with separate grants.

A temporary engine client checked rejection of empty and 256-byte
writes. It observed 91 startup bytes before the first matching reply.
After `step7-sync` with LF it sent 255 lowercase z bytes and LF separately.
The board echoed all 255. A line of 256 uppercase X bytes split across
writes produced `ERR too long` followed by a valid `recover` echo.
The client then sent 99 batches (003 through 101) of 24 separate
seven-byte requests each, from `003-00` through `101-23` with LF.
It sent each batch back to back and waited for the complete reply before
the next batch. All 56,260 bytes from reply 1 through 2,379, including the
error line, matched in order. A final read after 100 ms found no extra data.

A private test harness drove the Rust desktop monitor worker directly
without rendering. Each of 4,000 sends contained `s`, a four-digit
index (0000 through 3999), 249 lowercase a bytes and LF. It waited at
least 25 ms between sends and paused at 550 outstanding reply bytes.
An immediate second send while pending was refused every time. The
worker matched replies 2,380 through 6,379 incrementally over 112.23 s,
with no unexpected bytes or rate warning. Of 1,096,000 received bytes,
the retained tail matched the last 1,048,576 bytes exactly. The first
47,424 bytes had rotated out. This tests bounded history and ordered
traffic at the stated pacing. It does not qualify GUI rendering speed,
unpaced overload or electrical timing.

**Serial display load · 2026-12-20, Linux x86-64.** On the same
ESP32 at USB 3-2, engine run `desktop-38d9fb82f8ffe819f8290fb52c2043d5`
used the same profile, core, uploader and non-application hashes above.
[Stream sketch](fixtures/esp32-stream.ino) SHA-256
`49d9e87a7e6d2a996cb3dbfd3e1bda3d4706726e72bbe02470db7897d6e0ef5b`,
application SHA-256 at 0x10000
`1a052bc89eb348d7786f388e96bb7c6128aa6968fc7d7e765b5d2bee702ffb4c`.
Esptool verified 305,392 bytes. An early run showed the burst warning
and exposed a blank viewport when short records rotated out. A regression
test now checks that the newest row stays visible under that condition.
See the [release measurements](rust-ui/PERFORMANCE.md#serial-monitor)
and [reproduction steps](rust-ui/README.md#serial-display-load).

**Interrupted ESP32 upload and recovery · 2026-12-20, Linux x86-64.**
On the same CP2102 at USB 3-2 a temporary engine harness built the
[echo sketch](fixtures/esp32-echo.ino) once for `esp32:esp32:esp32`
with Arduino-ESP32 3.3.12. Run `desktop-d1f2ecb513e6205ef45283b0c3a4167c`
used the same echo source and three non-application hashes as above.
Application SHA-256 at 0x10000 was
`57cd3a4b3b9abdff9b5e460a9ed285e10d67eed0d6705128fe578d588c950754`.

The harness observed successful host writes to the tty, decoded SLIP
frames and called `Upload::cancel` after three of ten compressed
application blocks at 9.75 s. SiFlux returned `Uncertain("cancelled")`
at 10.14 s. The block count reflects host writes only. The flash
contents at interruption were unknown. No uploader or tty holder remained
and no automatic retry occurred.

After a fresh inventory, identity and manifest check, a separate grant
authorized the same in-memory image. Esptool 5.3.1 reported all four
regions verified (305,696 bytes in 20.04 s). No rebuild or whole-chip
erase occurred. A separately approved 115200 baud 8N1 monitor received
the echo banner, sent `restore-9021` with LF and received
`ESP32 #1 [12] restore-9021` with CRLF. The port was released.
This covers software cancellation through the desktop engine. The GUI
cancel control has separate widget tests. Power loss, USB removal during
write and independent flash readback were not exercised.

**Physical USB removal during flash · 2026-12-20, Linux x86-64.**
Engine run `desktop-bebb7560b90e8d9ec4bd6b303f293977` built the same
[echo sketch](fixtures/esp32-echo.ino) once with the profile, tools and
non-application hashes above. The application SHA-256 at 0x10000 was
`91368fbb459aa8210c74ea06fb412360fc99f74867721552d8f999b0361b0a8d`.

The operator unplugged the CP2102 after the temporary harness observed
the first compressed application block. The host had accepted five of
ten blocks when SiFlux returned `Uncertain("Serial connection closed")`
13.07 seconds into the attempt. The USB device and tty disappeared,
esptool exited and the harness held no tty descriptor. No automatic
reopen or retry occurred. The number of blocks programmed is unknown.

On reconnect Linux reused USB 3-2 and `/dev/ttyUSB0` with new USB and
tty sysfs objects. Inventory matched cp210x, `10c4:ea60`, serial `0001`.
The port was free. After reidentification, manifest comparison and fresh
approval, the engine used the same in-memory image. Esptool 5.3.1 verified
all four regions (305,696 bytes in 20.12 s). A fresh 115200 baud 8N1
monitor received the echo banner and returned `ESP32 #1 [12] replug-10472`
with CRLF after sending `replug-10472` with LF. Closing released the tty.
This covers one physical removal during application transfer. Recovery
from interruption of other regions and independent readback remain untested.

**Competing serial clients · 2026-12-20, Linux x86-64.**
With the same CP2102 and echo firmware left connected after recovery,
a controlled process opened the tty read-only without taking any lock.
A separate SiFlux engine monitor refused it as in use. The holder's
termios settings were unchanged. After release a fresh SiFlux monitor
acquired the device. Another SiFlux process was denied by the USB lease
and a nonprivileged external open failed with `EBUSY`. After the owner
closed, a fresh 115200 baud session sent `lease-11082` with LF and received
`ESP32 #2 [11] lease-11082` with CRLF. No tty holder remained.

Monitor and upload share the [Linux open path](src/desktop/ports/upload/serial.rs).
It checks visible descriptors before open and again after taking the tty
locks, before configuration. Each scan budgets one second and 131,072
directory entries. A PTY test covers an opener racing the first scan
and release of exclusive mode on refusal. Only the monitor was exercised
on hardware in this test. No flash was attempted. Procfs visibility and
privileged access limit protection against external programs.

**Forced monitor termination · 2026-12-20, Linux x86-64.**
A temporary desktop engine process held a read-only 115200 baud monitor
on the same CP2102 at USB 3-2. The harness confirmed its open descriptor
for `/dev/ttyUSB0` and a second process received the USB busy error.
After `SIGKILL` and confirmed exit, no visible tty holder remained and
a separate nonblocking exclusive USB lock succeeded. The harness released
that lock and rechecked the same USB and tty sysfs identities. A fresh
TX-enabled monitor sent `crash-12061` with LF and received
`ESP32 #3 [11] crash-12061` with CRLF. The port was free after close.
No replug or flash was needed. This covers a standalone monitor process.
See the upload termination and full desktop recovery runs below.

Reproduce the lease check without hardware using
`cargo test --locked --offline --all-features killed_monitor_releases_usb_lease_for_fresh_session`.
The [test](src/desktop/ports/monitor.rs) reuses the simulated USB identity
with a new PTY pair. Only the bench run reopened the same physical tty.

**Forced termination during ESP32 upload · 2026-12-20, Linux x86-64.**
Run `desktop-37dfce1fcfa6c4ae5b57214ebb4cb8be` built the
[echo sketch](fixtures/esp32-echo.ino) once for `esp32:esp32:esp32`
using the same core and non-application hashes as above. Application
SHA-256 at 0x10000 was
`92c1d54bd3add80f875e811b958e121521c4403f383b0a19ce3e9ba286de84cd`.

A temporary harness retained the in-memory build in a separate parent.
The engine upload process received SIGKILL at 9.46 s after successful
host writes of three of ten compressed application blocks. The number
programmed is unknown. The killed process could return no verdict.
The harness reaped the namespace supervisor and esptool launcher, both
killed by signal 9. The other esptool process was also gone. No visible
tty holder remained and a nonblocking USB lock succeeded. No automatic
retry occurred. The private upload directory survived (55 MiB including
the unpacked tool). After recovery we removed only
that attempt's directory, having checked all four staged firmware hashes.
The restart cleanup test below covers the subsequent implementation.

With the same CP2102 at USB 3-2, unchanged USB and tty identities and
a fresh grant after comparing the complete manifest, esptool 5.3.1
verified all four regions (305,696 bytes in 20.25 s). A new 115200 baud
8N1 session received the echo banner, sent `rescue-13051` with LF and
received `ESP32 #1 [12] rescue-13051` with CRLF. No replug or rebuild
was needed. This covers engine process death during application transfer.
This run did not exercise desktop restart or independent flash readback. The [Linux supervisor test](src/process.rs)
checks descendant cleanup without hardware.

**Restart cleanup and interrupted upload warning · 2026-12-20, Linux x86-64.**
The [shared AVR and ESP32 staging code](src/desktop/ports/upload/stage.rs)
uses the existing tool-root lock. An atomic marker rename immediately
before tool launch distinguishes a possible write from preparation.
The desktop checks the configured root on startup, removes recognized
temporary files and retains a possible-write warning until acknowledged.
This grants no hardware access. See the [operator instructions](rust-ui/README.md#upload-recovery).

Run `desktop-8678d647b602dd4305449280384c8aa1` used the same echo source,
profile, core and non-application hashes as above. Application SHA-256
at 0x10000 was
`707ebd0871e5e758743a66f218b54ebf812d2c1ef0c487bdb00830ed4815710e`.
A competing recovery process was denied while the engine held the
tool-root lock. All four staged hashes still matched. SIGKILL stopped
the engine at 9.69 s after the host sent three of ten compressed
application blocks. Device contents at interruption were unknown.
No orphaned uploader or visible tty holder remained.

A new process ran startup recovery on the real 55 MiB staging directory.
Only a 25-byte warning marker remained. A second process observed and
acknowledged the warning. After reidentifying USB 3-2 and comparing the
manifest, a fresh grant authorized the in-memory image retained by the
test parent. Esptool 5.3.1 verified all four regions (305,696 bytes in
20.07 s). The directory was gone. A new 115200 baud 8N1 session received
the banner and `ESP32 #1 [12] rescue-14062` with CRLF after sending
`rescue-14062` with LF. The port was released.

Separately, two launches of the release desktop under headless Sway
displayed the warning for an unacknowledged fixture. Widget tests cover
acknowledgment. Physical AVR recovery, storage failure and independent
readback remain untested.

**Full desktop crash recovery · 2026-12-20, Linux x86-64.**
In an isolated headless Sway session (`1280×800`) with a separate `0700`
`SIFLUX_HOME`, the release GUI (`bf11439`) opened
[esp32-echo.ino](fixtures/esp32-echo.ino), built once for
`esp32:esp32:esp32`, reviewed all four regions on `/dev/ttyUSB0`
(CP2102 `10c4:ea60`, serial `0001`, USB `3-2`, no chip erase), and
started a live upload. After `.siflux-upload-v1/.writing` appeared and
`esptool` ran for four seconds under `unshare --kill-child=KILL`,
`SIGKILL` terminated the GUI process (`93592`). Within 0.5 s all three
`esptool` child processes exited and `/dev/ttyUSB0` was released.

Relaunching the release GUI with the same `SIFLUX_HOME` automatically
removed the staged binaries, `esptool` and `_MEIcohhGD` while keeping
only `.writing`. No port was opened and no upload was retried. The GUI
displayed **Upload interrupted** with the uncertain-firmware warning;
clicking **Acknowledge** removed `.siflux-upload-v1/`.

Recovery was then completed entirely through the GUI: reopen
`esp32-echo.ino`, rebuild for `ESP32 Dev Module`, re-review and approve
`/dev/ttyUSB0`, verify all four regions (`305,696` bytes in `22 s`),
and confirm the stage directory was removed and the port released.
A fresh GUI **Tools → Connect serial monitor…** session at 115200 baud
8N1 with TX enabled received `SiFlux ESP32 echo v1`, sent
`crash-rec-1501` with LF and displayed
`ESP32 #1 [14] crash-rec-1501` (`121 bytes · 0 omitted`). Manual
disconnect released `/dev/ttyUSB0`. Closing without acknowledging
remains covered by the widget test
`upload_recovery_waits_for_dialog_and_acknowledgement`. Physical AVR
crash recovery, storage failure and independent readback remain untested.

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
