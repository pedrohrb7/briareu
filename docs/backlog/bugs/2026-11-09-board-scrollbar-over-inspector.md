# The board's sideways scrollbar is drawn over the overlaying inspector

- **Status:** Fixed (2026-11-12)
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

Not confirmable from the code. The DOM paint order is correct: `.panelSlot` is `position: absolute` with `--z-panel`, above `.mainColumn`. WebKitGTK draws the native overlay scrollbar of a composited scroller on its own layer, outside CSS stacking, which fits the three stacking tricks that failed earlier (`isolation: isolate`, and `will-change: transform` on the board and on the inspector).

Reproduction was confirmed by the user on their real desktop session on 2026-11-12, not only under Xvfb.

## Fix

CSS only, decided with the user, in `src/pages/OrchestrationPage.module.css`. Under `@media not (min-width: 1200px)` (the exact complement of the docked query) and while `.workspace:has(.panelSlot)` matches (the inspector is open), the native scrollbars of `.mainColumn` and its descendants (board, lanes, graph, activity) are hidden with `scrollbar-width: none` and `::-webkit-scrollbar { display: none }`. Nothing changes overflow, `inert` or `aria-hidden`, so the visible part still scrolls by wheel and trackpad, stays clickable, and keeps its scroll positions. The two media queries must change together (noted in a CSS comment).

Validated by the user in the real app (their desktop session) on 2026-11-12.

No automated regression test, by the user's decision: paint order is not observable in jsdom.

Trade-off recorded by the review: where scrollbars take layout space (WebView2 on Windows, or GTK with overlay scrolling off), hiding them shifts the visible lanes by about one scrollbar width when the inspector opens or closes. Not seen on the user's Linux setup.
