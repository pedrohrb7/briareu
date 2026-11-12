# Succeeded, failed and interrupted dots have the same shape

- **Status:** Fixed (2026-11-12, uncommitted working tree, delivered as one batch; validated by the user in the real app on 2026-11-12)
- **Reported:** 2026-11-09
- **Severity:** medium
- **Environment:** local, desktop app, every theme and mode

## Steps to reproduce

1. Run a manual orchestration where one worker succeeds, one fails and one is interrupted (Ctrl-C during `briareu run`).
2. Open its board in the desktop app and compare the dots of the three cards; look at them through a protanopia or deuteranopia simulation.

## Expected behavior

`DESIGN_SYSTEM.md` (principle 2 and the Worker states table): succeeded is a solid dot, failed a diamond, interrupted two bars, so a state reads without color.

## Actual behavior

All three are the same solid circle; only the color and the words differ. Under the simulations the three dots look alike, and only the words and some lightness difference tell them apart. Found during the visual check of the theme delivery (theme spec, step 7).

## Root cause

`src/ui/Dot.module.css` gives `.ok`, `.fail` and `.warn` only a color (`--dot-color`) on the shared round `.dot`; no shape is drawn for them.

## Fix

Decided with the user: failed and the danger tone are a diamond, succeeded and the success tone a solid dot, interrupted alone two bars (two pixel-snapped boxes, each a third of `--size-dot`), warning stays round. Glyphs are drawn on pseudo-elements; `--dot-backdrop` lets the activity rail cut the glyphs against its background. A `data-shape` attribute exposes the shape for tests, and `SHAPE` is typed in `Dot.tsx`.

- Files: `src/ui/Dot.tsx`, `src/ui/Dot.module.css`, `src/components/activity/ActivityView.module.css`, `DESIGN_SYSTEM.md` (two notes).
- Regression test: `src/ui/Dot.test.tsx`.
- Validated by the user in the real app on 2026-11-12.
