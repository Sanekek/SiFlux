# Designing SiFlux

Use these suggestions flexibly. The user's direction comes first.

## Match the workflow to the request

- **Specific change or bug** — Implement it directly. “Dim the divider” needs no previews.
- **Open-ended redesign** — When there's a meaningful choice, show a few distinct options labeled A/B/C. Use real app content, make previews interactive where useful, and briefly recommend one.
- **Preview only** — Leave the app untouched. When the user says “go with B,” implement B with their refinements. Skip another approval round.

## Keep it familiar

- Follow nearby controls and the [shared theme](../rust-ui/src/theme.rs). Adapt references to SiFlux's compact spacing, monospace text, tiny corner radii and subtle transitions.
- Give text buttons quiet outlines. Dense choices like baud presets can stay unboxed.
- Keep everyday actions visible while lists scroll. Tuck advanced details away without hiding warnings or errors.
- An option that is on or off by itself, such as “Match case”, is a `toggle`: blue while on, dim while off. A slightly lighter gray alone does not show it.
- A window that is about one thing that is on or off has a `switch` for it in its title bar, left of ×.
- Menus have rows of 24 with a line between groups and the keys at the right. `item`, `separator` and `context_menu` do that. What cannot be used now stays in its place, but dimmed.
- In menus, lists and other popups, the highlight of a row reaches the edges and follows the corners. Put the rows in `edge_rows` and paint their background with `fill_row`. The row under the pointer is `HOT`, a very dark blue.
- Check hover, selection, keyboard focus and narrow layouts where relevant.

## Texts of a circuit

- `NAME` is for what a part is called and for 5V, 3V3 and GND on the board. The other pins of the board have the darker `PIN`, and values and the pins of parts the even darker `DETAIL`. All are darker than the symbols.
- Above or below a part, its name and value share a line. Beside it, the value is below the name, and both keep to the side of the part.
- Write nothing that the drawing shows already, such as the color of an LED.
- A part without any wire is darker until someone turns to it, and so is what the highlight mode leaves out. Darken the colors with `Dark` and keep them solid, because lines show through each other in a transparent part.

## Selected parts

- Blue marks what is selected in a circuit: `SELECTED` and the colors beside it in the theme. Keep it for that; menus have the much darker `HOT`. The frames are solid with square corners, because dashed ones stand for what goes away.
- The texts of a selected part are blue too, and its symbol has a slight blue tint. A thin frame and half of that blue show what a click would select, and one around several parts shows what moves together.

## Wires

`PRICES` in [`wires/`](../wires/src/lib.rs) says what a turn, a crossing or a wire near a part costs in pixels of wire. Judge a change by numbers and by eye, on many circuits:

```sh
mkdir -p /tmp/wires/in /tmp/wires/out
SIFLUX_ROUTES=/tmp/wires cargo test -p siflux routing_report -- --ignored --nocapture
```

This prints the score of each circuit (lower is better) and puts a picture of it in `out`. Projects or circuits in `in` count too. `SIFLUX_ONLY=keypad,bus` picks some, and `SIFLUX_SEED=100` makes others that nobody has tuned for.

- Two nets never touch, and no wire covers a part that leaves room for it.
- A part that moves takes its own wires along and leaves the others where they are.
- While a part is dragged, a frame has 16 ms for everything. The search runs on its own thread, and a frame waits up to 8 ms for it. After that the old wires stretch until the new ones are there.

## Places of parts

- Every edit goes through [`apart.rs`](../rust-ui/src/canvas/apart.rs), so none can put a part on another one. New ways to edit a circuit need no check of their own.
- A dragged or new part is always drawn where it lands, with its name and wires. Where the pointer is, only a light outline without a name shows it, and only if that is somewhere else. The landing place must not jump between two sides that are about as close.
- The middle of a part snaps to the grid of 20, and the pins of a board and of nearly all parts are whole steps from there. So a part can be level with any pin, and the wire between them is straight. Keep new symbols that way.
- [`neat.rs`](../rust-ui/src/canvas/neat.rs) tidies up a whole circuit. It compares many arrangements by a guess and the best few by the score of their real wires. After a change, look at the pictures of `tidy_report`. It takes the same settings as `routing_report` and draws each circuit before (`-1`) and after (`-2`).
