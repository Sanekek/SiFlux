# Embedded Lab

**Desktop work targets [Rust](rust-ui/README.md).** Start in `rust-ui/` for UI, circuit editing, routing and performance work. `rust-ui/` is the sole desktop frontend and the authoritative desktop application; the shared engine remains Rust in the repository root. The former Qt/C++ prototype has been removed. Qt is unsupported: there is no Qt frontend, dependency, fallback or development target. Do not use historical Qt results or open checks in M3 and M4 to prioritize desktop work or claim Rust coverage. All future desktop, circuit, routing, accessibility and performance work targets Rust only.

[M1b](M1B.md), [M3](M3.md) and [M4](M4.md) remain open. [M2](M2.md) passed on Linux x86-64. Later work awaits approval. ROADMAP.md authorizes no tool runs, downloads or hardware access. Before architectural changes read GOAL.txt, ROADMAP.md and relevant REVIEW.md decisions.

**Current focus: Linux.** Defer Windows and macOS implementation, testing and qualification until the user explicitly resumes them. Preserve existing cross-platform support and CI. Keep deferred checks open without blocking Linux work or recommending them as the next step.

For UI work, [DESIGN.md](DESIGN.md) offers optional guidance on SiFlux’s style and when to preview ideas. Use judgment and follow the user’s direction.

## Changes

- Inspect first. Preserve unrelated work. No repository initialization, history rewrites, commits, pushes or publishing without instruction.
- Keep changes small, failure-tested and free of speculative interfaces, generated bulk and unjustified dependencies. Update setup, support, limitations and milestone status.
- Use stable Rust, declare MSRV and commit the application lockfile when authorized. Verify pinned APIs against upstream docs, source and installed help. Before adoption record provenance, maintenance, platforms, native dependencies, licenses and redistribution duties. Escalate licensing doubts before linking or shipping.
- Start with one library/CLI package. Split modules into crates only for concrete consumer, dependency or process boundaries. Isolate logic from GUI, MCP and OS handles. Validate typed requests centrally. Give actionable errors and document production panic invariants.
- Reserve stdout for machine results or exclusively MCP messages, stderr for diagnostics. Bound untrusted and self-growing data: requests, tool and provider output, concurrency, runtime, rolling histories and pages. Do not cap the user's own content (files, circuits, libraries, projects, chats) at sizes real work can reach; for suspiciously large content ask once and let the user proceed. Keep hard bounds only where tools, protocols or hardware require them or far beyond any real use. Flag gaps and truncation. Avoid UI blocking, eager backends and idle polling.

## Enforcement

- Trusted local work may use explicitly approved fixtures and tools without a sandbox. Apply portable rules on each implemented host. Never execute untrusted code without tested OS isolation of files, resources, network and devices. Otherwise refuse it.
- Enforce agent restrictions before exposing tools. Hardware rules apply in every mode from first device access.
- Keep provider sign-in in official clients. Never access subscription credentials, mimic clients or bypass controls. Verify current official terms and policies before any integration. Disable uncertain paths.
- Treat all inputs, outputs and dependencies as untrusted. Opening only parses bounded data. No project-selected executables, implicit installs, network access or automatic builds. For local and restricted builds require trusted snapshots and approved tools, configuration, environment and dependencies.
- Confine files to trusted roots. Reject traversal, escaping links, junctions and path swaps. Prefer validated private staging. Protect approvals, checks and authoritative evidence from agent writes. Redact secrets and host paths from exports.
- Use argument arrays, native paths and OS caches. Test spaces, Unicode, CRLF and permission failures. Drain both streams concurrently. Control descendants on timeout, cancellation and client exit. Test Unix process groups natively. Resume native Windows Job Object tests when Windows work resumes. Processes alone provide no sandbox.
- Delegate explicit, budgeted operations only. Arguments, projects and models grant no authority. Deny shell access, arbitrary flags, unrestricted files and listeners. Restrict host agents separately. Never weaken checks, alter protected evidence or conceal failures.
- Deny physical actions by default, including potentially resetting port opens, probing, sending, halting, resetting and flashing. Immediately before use verify trusted operator consent for device, action, payload/image and expiry. Reject ambiguity. Enforce cross-process and cross-client exclusivity. Release monitoring before upload. On disconnect or uncertainty stop and reidentify. Never blindly retry or reopen. Mark interrupted writes uncertain.

## Verification

Follow ROADMAP.md trace and verdict rules. Preserve units, stable IDs, deterministic order, input identities, backend versions, coverage and gaps. Never fabricate results or infer electrical behaviour from logs, exit codes or uploads. Distinguish mocks, replay, emulator and independent bench evidence.

Run offline hardware-free tests in native Linux CI. Full qualification still requires native Windows and macOS results. Gate real tools and hardware explicitly. Report compile, runtime, display and bench support separately. Benchmark release builds on documented workloads before claiming performance.

For applicable Rust changes generate the initial lockfile normally and run

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

For M2 run the [offline protocol checks](M2.md#reproduce). For desktop and circuit work run the [Rust desktop checks](rust-ui/README.md#scope-and-checks) and applicable shared engine and protocol checks. Keep physical operations disabled. Check documentation references and consistency. Report files changed, exact checks and results, reproduction steps, omissions, risks and next gate. Wait for a request before proceeding.
