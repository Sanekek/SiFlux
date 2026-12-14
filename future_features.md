# Future SiFlux features

Revisit once the core app is stable. These ideas are outside the approved [roadmap](ROADMAP.md).

1. **Executable requirements** — Let users approve measurable rules such as “D13 goes high within 20 ms of a press.” Keep checks fixed during repairs.
2. **Automatic failure discovery** — Simulate bounce, rapid presses and conflicting inputs. Reduce each failure to its smallest reproducible sequence and save it as a regression test.
3. **Interactive timeline** — Click a failed check to jump to the exact signal transition. Highlight the wire, pin and relevant firmware where trace data supports the link.
4. **Coordinated repairs** — Preview AI-proposed wiring and code changes together. Rerun the same checks and compare before-and-after waveforms, preserving both runs.
5. **Simulation vs. hardware** — Once bench access is approved, compare simulated traces with independent measurements. Replay recorded inputs to investigate discrepancies.

**First demo to aim for** — Find a button bounce that counts twice, replay it, review a fix and show that the same input now counts once.
