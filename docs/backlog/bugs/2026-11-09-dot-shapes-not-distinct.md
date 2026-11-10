# Succeeded, failed and interrupted dots have the same shape

- **Status:** Open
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

Not fixed yet.
