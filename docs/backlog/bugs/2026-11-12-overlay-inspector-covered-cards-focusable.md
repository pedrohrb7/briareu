# Cards covered by the overlaying inspector stay in the tab order

- **Status:** Open
- **Reported:** 2026-11-12
- **Severity:** low
- **Environment:** local, desktop app, window narrower than the 1200 px docked breakpoint (inspector overlays the board)
- **Source:** agent run: diagnose pass of [the board scrollbar bug](2026-11-09-board-scrollbar-over-inspector.md)

## Steps to reproduce

Not reproduced in the app yet. Expected from the code:

1. Open the app with a window narrower than 1200 px.
2. Open a leader orchestration and click a card, so the worker inspector overlays the board.
3. Press Tab repeatedly.

## Expected behavior

Keyboard focus never lands on a card or control hidden behind the inspector.

## Actual behavior

Expected from the code, not observed: the covered cards and controls stay focusable, so focus can land on an element hidden behind the panel.

Evidence: `src/pages/OrchestrationPage.tsx` ~292-385. The board and `.panelSlot` are siblings, with no `inert` or `tabindex` handling in overlay mode.

## Root cause

Not diagnosed yet beyond the evidence above. Constraint for any fix: the board must stay partly visible and clickable (clicking another card switches the inspector), so the whole board cannot be made inert; only the covered part can be.

## Fix

Not fixed yet.
