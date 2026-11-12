# The remove control of a command chip covers the end of the command

- **Status:** Fixed (2026-11-12, uncommitted working tree, delivered as one batch; validated by the user in the real app on 2026-11-12)
- **Reported:** 2026-11-10
- **Severity:** low
- **Environment:** local, desktop app (WebKitGTK under Xvfb), 1440x900, Quiet dark; the same in every theme

## Steps to reproduce

1. Open **New orchestration** (either mode).
2. Under "Commands workers may run", press **+ Add**, type `npm test` and press Enter.
3. Move the pointer over the `npm test` chip, or move focus into it with Tab.

## Expected behavior

The whole command stays readable while the remove control is shown, as the chip in `new.html` reads.

## Actual behavior

The remove control appears over the right end of the chip and hides the last characters: the chip reads `npm te ×`. A short command such as `node` is not affected; any command longer than the space the control leaves is cut.

## Root cause

`.remove` in `src/components/new-orchestration/AllowlistEditor.module.css` is positioned absolutely over the chip's end (`inset-inline-end: 0`, on `--color-surface-strong`) so that showing it does not change the chip's width. It therefore draws over the command's last characters. Found during the phase 2a step 22 desktop check; not caused by that step.

## Fix

The remove button is now in the chip's flex flow with reserved space (`flex: none`, a negative inline-end margin replacing the chip padding, transparent at rest), so the chip width does not change and the command is never covered.

- File: `src/components/new-orchestration/AllowlistEditor.module.css`.
- Regression test: none, by the user's decision. The change is CSS-only and not observable in jsdom; the user validates it manually.
- Validated by the user in the real app on 2026-11-12.
