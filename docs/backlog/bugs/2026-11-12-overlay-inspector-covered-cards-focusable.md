# Cards covered by the overlaying inspector stay in the tab order

- **Status:** Fixed (2026-11-12)
- **Reported:** 2026-11-12
- **Severity:** low
- **Environment:** local, desktop app, window narrower than the 1200 px docked breakpoint (inspector overlays the board)
- **Source:** agent run: diagnose pass of [the board scrollbar bug](2026-11-09-board-scrollbar-over-inspector.md)

## Steps to reproduce

Reproduced: confirmed by the user at 960x600 on 2026-11-12.

1. Open the app with a window narrower than 1200 px.
2. Open a leader orchestration and click a card, so the worker inspector overlays the board.
3. Press Tab repeatedly.

## Expected behavior

Keyboard focus never lands on a card or control the user cannot see behind the inspector.

## Actual behavior

The covered cards and controls stay focusable, so focus can land on an element hidden behind the panel, and the last lane could never scroll out from under the panel.

Evidence: `src/pages/OrchestrationPage.tsx` ~292-385. The board and `.panelSlot` are siblings, with no `inert` or `tabindex` handling in overlay mode.

## Root cause

Below the 1200px docked breakpoint the inspector (`.panelSlot`, absolute, `src/pages/OrchestrationPage.module.css`) covers the main column visually and for hit testing, but not for focus or scroll geometry. The browser's focus reveal treats the scroller's whole box as visible, and the board had only `--space-6` of end padding, so the last lane could never scroll out from under the panel.

Constraint kept: the board must stay partly visible and clickable (clicking another card switches the inspector), so the board is not made inert.

## Fix

Approved by the user, validated by the user in the real app on 2026-11-12.

- While the inspector overlays (`.workspace:has(.panelSlot)` under `@media not (min-width: 1200px)`), `--inspector-cover: var(--size-inspector)` gives the board (`.board` `padding-inline-end`) and the graph (`.canvas` padding) inspector-width end room plus `scroll-padding-inline-end`.
- New hook `src/hooks/useRevealBesideInspector.ts`, wired on the workspace: for keyboard-originated focus (document-level capture `keydown`/`pointerdown`), if the focused element's rect overlaps the panel's, the outermost horizontal scroller below the column (more than 1px of overflow) is scrolled so the element starts at the scroller's resolved inline-start padding. RTL aware; no `inert`, no focus trap; docked mode is a no-op by geometry.

Files: `src/hooks/useRevealBesideInspector.ts`, `src/pages/OrchestrationPage.tsx`, `src/pages/OrchestrationPage.module.css`, `src/components/board/Board.module.css`, `src/components/graph/GraphView.module.css`, `src/test/layout.ts` (mockRects), `src/CLAUDE.md` (Testing).

Regression test: `src/pages/OrchestrationPage.test.tsx`, "keyboard focus under the overlaying inspector"; unit tests in `src/hooks/useRevealBesideInspector.test.ts`.
