# Cancelled and queued dots have the same shape

- **Status:** Open
- **Reported:** 2026-11-12
- **Severity:** medium
- **Source:** agent run: code review of the batch fixing the dot shapes, cancel dialog title and command chip
- **Environment:** desktop app, every theme and mode

## Steps to reproduce

Not reproduced in the running app yet; the evidence is the code and the design system.

1. Run a manual orchestration with one queued worker and one cancelled worker.
2. Open its board and compare the dots of the two cards, also through a color-blindness simulation.

## Expected behavior

`DESIGN_SYSTEM.md` (principle 2, line 12, and the Worker states table): cancelled is a square (the leader's dormant state reuses it), so it reads differently from queued without color.

## Actual behavior

By the code, cancelled and queued share the thin idle ring, and both are idle gray, so they look alike with or without color vision deficiency. Dormant uses a dashed ring.

## Evidence

- `src/ui/Dot.tsx:24`: `SHAPE` maps cancelled to the thin idle ring, the same shape as queued.
- `DESIGN_SYSTEM.md` line 12 and the Worker states table: cancelled is a square.

## Root cause

`SHAPE` in `src/ui/Dot.tsx` has no square shape for cancelled. Not confirmed in the running app.

## Fix

Not fixed yet.
