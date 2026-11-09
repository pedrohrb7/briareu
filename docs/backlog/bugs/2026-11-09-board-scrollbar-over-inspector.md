# The board's sideways scrollbar is drawn over the overlaying inspector

- **Status:** Open
- **Reported:** 2026-11-09
- **Severity:** low
- **Environment:** local, desktop app on Linux (WebKitGTK 2.x through Tauri 2, Xvfb), dark and light themes, 960x600 window (any width under the 1200 px docked breakpoint where the lanes do not fit)

## Steps to reproduce

1. Start the desktop app with a window of 960x600.
2. Open a leader orchestration whose board has three lanes (for example Queued, Done and Problems), so the board scrolls sideways.
3. Click a card to open the worker inspector, which overlays the board below 1200 px.

## Expected behavior

The inspector covers the board completely, including the board's scrollbar.

## Actual behavior

The board's horizontal overlay scrollbar (a 3 px grey bar about 75 px above the bottom of the window) is drawn across the inspector, through its event rows.

## Root cause

Not confirmed. WebKitGTK draws the overlay scrollbar of the board's scroller (`.board` in `src/components/board/Board.module.css`, `overflow-x: auto`) above the inspector (`.panelSlot` in `src/pages/OrchestrationPage.module.css`, `position: absolute` with `z-index: var(--z-panel)`). The layout predates phase 2a step 18 (same CSS at commit `ca137bd`). These were tried, each with a full app restart, and none changed it: `isolation: isolate` on the main column, `will-change: transform` on the board, `will-change: transform` on the overlaying inspector. That suggests the scrollbar is a separate layer of the threaded compositor rather than part of the page's paint order. Ideas not tried yet: hiding the board's scrollbar while the inspector overlays it, or making the inspector a sibling outside the scrolled area's compositing tree.

## Fix

Not fixed yet.
