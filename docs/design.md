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
- Check hover, selection, keyboard focus and narrow layouts where relevant.
