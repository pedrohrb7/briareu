# The cancel orchestration dialog puts the whole goal in its title

- **Status:** Fixed (2026-11-12, uncommitted working tree, delivered as one batch; validated by the user in the real app on 2026-11-12)
- **Reported:** 2026-11-09
- **Severity:** medium
- **Environment:** local, desktop app (WebKitGTK under Xvfb), every theme and mode, worst at the 960x600 minimum

## Steps to reproduce

1. Create a leader orchestration whose goal has several lines or a few hundred characters (for example a goal with a pasted code block).
2. Open it; on the plan review screen click **Cancel orchestration**.

## Expected behavior

The dialog names the orchestration briefly, as the page header does (one line, cut with an ellipsis), and its sentence and actions stay in view.

## Actual behavior

The title is `Cancel "<the whole goal>"?`, with every line of the goal. A long goal fills the dialog; at 960x600 the dialog grows past the window and pushes the sentence and the actions to its bottom edge. Found during the visual check of the theme delivery (theme spec, step 7), in all four combinations of theme and mode.

## Root cause

`cancelOrchestrationTitle(summary.goal)` in `src/components/board/messages.ts` (used by `CancelOrchestrationDialog.tsx`) interpolates the full goal instead of a short title.

## Fix

`cancelOrchestrationTitle` now uses `oneLine(goal, 48)` from `src/lib/format.ts` (first line, cut with "..."), as the page header does. `.title` in `src/ui/Dialog.module.css` also gets `overflow-wrap: anywhere` so an unbroken string cannot overflow.

- Files: `src/components/board/messages.ts`, `src/ui/Dialog.module.css`.
- Regression tests: `src/components/board/messages.test.ts`; `src/components/board/OrchestrationMenu.test.tsx` ("titles the dialog with the first line of a long multi-line goal").
- Validated by the user in the real app on 2026-11-12.
