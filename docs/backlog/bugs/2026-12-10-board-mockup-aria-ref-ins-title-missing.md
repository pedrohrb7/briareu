# The board mockup references the id ins-title but no element has it

- **Status:** Open
- **Reported:** 2026-12-10
- **Severity:** low
- **Environment:** `docs/concepts/ui-mockups`

## Steps to reproduce

Source: agent run: protection-settings, task 2, frontend-react.

1. Open `docs/concepts/ui-mockups/screens/board.html`.
2. Search for `ins-title`.

## Expected behavior

Every `aria-labelledby` reference points at an element that exists.

## Actual behavior

Line 86 has `<aside class="inspector" id="insp" aria-labelledby="ins-title" hidden>`, but no element in `board.html` has `id="ins-title"`. Evidence: `docs/concepts/ui-mockups/screens/board.html:86`. Pre-existing at HEAD.

## Root cause

Not diagnosed yet. Note: `assets/run.js:192` renders an `<h2 id="ins-title">` into the inspector at runtime, and other screens (`map.html`, `activity.html` and others) use the same empty hidden `aside`; the static file alone has a dangling reference.

## Fix

Not diagnosed yet.
