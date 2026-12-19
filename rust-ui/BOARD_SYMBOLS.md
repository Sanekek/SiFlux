# Compact board symbols

The Rust circuit builder uses **A · Compact** for every version 2 AVR and ESP profile. This replaces the old full-height list of pins. A new Mega 2560 starts at 200 × 180 canvas units, down from 158 × 1,290. The 89 catalog names still include 16 pairs of analog and digital aliases. Each pair represents one terminal.

## Add and find pins

1. Right-click the **board body** and choose **Add pin…**. Search by name or function, for example `D53`, `A15`, `GPIO36` or `ADC1`. The results list unused names in numeric order, with exact matches first.
2. Click a result or use ↑, ↓ and Enter. Hold Shift while clicking or pressing Enter to keep the picker open for another pin. Each addition can be undone separately. Esc closes the picker.
3. To connect directly, click a component terminal first, then right-click the board and add the destination pin. One Undo removes both the new wire and the terminal. For two visible terminals, click them as usual.
4. Right-click a terminal to **Hide pin**. Disconnect it before hiding it. To make an analog terminal digital on AVR, disconnect it, hide it and add the digital alias. On ESP use the existing ADC mode control.
5. Use [Pin inspector](README.md#pin-inspector) to browse the complete catalog and inspect nets. Its unwired count is a count of names, including aliases. **Reset view** refits the drawing after moving parts.

## Automatic layout

Read each family down the left column and then down the right, starting from the title end of the board. Pins follow numeric order even if added in reverse. For example, D1, D2, D5 and D10 stay in that sequence. Missing numbers take no space. Digital or GPIO pins precede analog pins within each column. Supply pins sit at the top and GND at the bottom. The layout rotates with the board.

The first ten visible terminals fit in five rows. Each additional pair takes one more 26-unit row. Hiding a pin closes gaps and removes any unneeded row. If adding a row would cover another part or label, make room around the board first.

Placement is automatic wherever you right-click. The editor compares the possible ways to divide each family across the two columns at the minimum height. It favors keeping families together, balanced splits, unobstructed pin exits and shorter paths to connected terminals. It accounts for detours around the board, shared pins, jumpers between board pins and reversed destination order. The orthogonal router then computes the wire paths. Pin positions can change as you wire or move parts. The newest pin is briefly highlighted when the picker closes.

Numeric order and compactness take priority over wire length. For example, the RGB fixture puts D5 on the left and D8 on the right although their loads are on the opposite sides. Allow space for wires to pass around the board.

## Profile examples

| Example | Behavior |
| --- | --- |
| Uno Rev3 | With one LED on D13, rails and D13 are enough. Use the Pin inspector to browse the full set. |
| Mega 2560 / 1280 | D53 takes one slot. If A0 is on the board, searching for D54 identifies A0. For a free terminal, choose its analog or digital name before wiring. |
| Nano variants | A6 and A7 stay analog-only where specified. Never create a digital alias by arithmetic across families. |
| Low-voltage AVR | Only supplies declared by the profile appear. Never assume 5V is present. |
| ESP32 family | Allow the width of GPIO names, preserve numbering gaps and show input-only, ADC and firmware restrictions where known. A GPIO with an ADC function remains one endpoint. Preserve the explicit ADC mode choice. SoC capability does not establish physical header availability. |

## Existing drawings and saved data

[Board layout](src/canvas/board.rs) resolves the visible terminals for [drawing](src/canvas/paint.rs), [hit tests and routing](src/canvas/geometry.rs), simulation and proposal review. The [shared validator](../src/design.rs) keeps the entire catalog and validates optional `board_slots` in version 2. The keys record visible pins. The signed row numbers are layout hints for older compact editors. Automatic layout recalculates all positions from the current drawing. Rows must be nonzero, unique and bounded by the profile's catalog size. Both names of an alias pair cannot occupy separate slots.

Opening a drawing leaves the file untouched. Without explicit slots, the editor shows the profile's supply and ground terminals plus wired signals. Any wired pin missing from a saved layout is shown automatically. Existing parts keep their coordinates, but the changed symbol size can alter clearance and wire routes. Inspect crowded drawings after opening. Changing to a profile with a different catalog recalculates placement. Unsupported wired endpoints still block the switch.

Pin placement alone leaves nets, endpoint IDs and the connectivity digest unchanged. Older readers that reject unknown fields cannot reopen drawings saved with `board_slots`. The version 1 fixed button kit retains its original geometry.

## Three choices

| Design | Best use | Main cost |
| --- | --- | --- |
| **A · Compact** | Everyday wiring. Show rails, connected terminals and pins explicitly kept visible. | Unused pins need an obvious way to be found and placed. |
| **B · All pins** | Scanning a small board or auditing assignments. Fixed positions are easy to learn. | Fit becomes unreadable on large boards. Even a four-sided version adds exits above and below the circuit. |
| **C · Split** | A dense design with separate controls, sensors and outputs. Place sections U1A, U1B and U1C near their loads. | Requires section ownership, navigation and persistent placement. |

Only A is implemented as a board layout. Very dense symbols can still grow tall. The complete searchable list is available separately in the inspector.

## Verification

Run the [desktop checks](README.md#scope-and-checks) and the [shared checks](../M4.md#checks). The geometry suite covers the RGB routes, the four rotations, numeric ordering across both columns, blocked exits, drag previews and dense GPIO placement. The UI tests cover every profile's initial geometry and growth, collision rejection, keyboard search, right-click placement, compatible board switches, persistence and Undo. A private 1366 × 768 Linux Wayland session checked the Mega picker, ordering from scrambled rows, the new pin highlight and growth from 18 to 19 terminals. Crowded editing and performance qualification remain open under [M4](../ROADMAP.md#m4--digital-circuit-workspace).
