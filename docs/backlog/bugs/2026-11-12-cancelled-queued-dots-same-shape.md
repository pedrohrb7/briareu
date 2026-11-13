# Cancelled and queued dots have the same shape

- **Status:** Fixed (2026-11-12, uncommitted working tree)
- **Reported:** 2026-11-12
- **Severity:** medium
- **Source:** agent run: code review of the batch fixing the dot shapes, cancel dialog title and command chip
- **Environment:** desktop app, every theme and mode

## Steps to reproduce

The user confirmed the symptom on their local run on 2026-11-12.

1. Run a manual orchestration with one queued worker and one cancelled worker.
2. Open its board and compare the dots of the two cards, also through a color-blindness simulation.

## Expected behavior

`DESIGN_SYSTEM.md` (principle 2, line 12, and the Worker states table): cancelled is a square, so it reads differently from queued without color.

## Actual behavior

Cancelled and queued shared the thin idle ring, and both are idle gray, so they looked alike with or without color vision deficiency. Dormant uses a dashed ring.

## Evidence

- `src/ui/Dot.tsx:24`: `SHAPE` mapped cancelled to the thin idle ring, the same shape as queued.
- `DESIGN_SYSTEM.md` line 12 and the Worker states table: cancelled is a square.

## Root cause

Confirmed: `SHAPE` in `src/ui/Dot.tsx` mapped cancelled to "idle", the class of queued's thin ring. Also, `src/components/activity/activityModel.ts` gave the worker-cancelled timeline entry the queued ring (dot "idle").

## Fix

Decided with the user: cancelled is a filled square in the idle color, drawn on `::before` inside the `--size-dot` box like the diamond and bars (whole pixels; the activity rail's `--dot-backdrop` mask is kept), with `data-shape` "square". Queued stays the thin ring; dormant keeps its dashed ring. The worker-cancelled timeline entry uses the cancelled dot, and a cancelled orchestration in the sidebar and home rows is a square too.

- `DESIGN_SYSTEM.md` line 118 corrected (dormant is the dashed ring, not the square) and the dot notes mention the square.
- `src/ui/StateText.test.tsx` updated: it asserted the old cancelled == queued shape.
- Files: `src/ui/Dot.tsx`, `src/ui/Dot.module.css`, `src/components/activity/activityModel.ts`, `src/ui/StateText.test.tsx`, `DESIGN_SYSTEM.md`.

Regression tests:
- `src/ui/Dot.test.tsx`: "draws cancelled as a square", "tells cancelled apart from queued", "keeps dormant a dashed ring", and the CSS-source check of the `.square::before` rule.
- `src/components/activity/activityModel.test.ts`: "marks a cancelled worker's entry with the cancelled dot, not the idle one of queued".

Validated by the user in the real app on 2026-11-12.
