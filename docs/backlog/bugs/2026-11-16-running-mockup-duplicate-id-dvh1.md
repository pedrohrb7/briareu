# The running mockup declares the id dvh1 twice

- **Status:** Open
- **Reported:** 2026-11-16
- **Severity:** low
- **Environment:** `docs/concepts/ui-mockups`

## Steps to reproduce

Source: agent run: apply-to-my-folder, task 34, frontend-react.

1. Open `docs/concepts/ui-mockups/screens/running.html`.
2. Search for `id="dvh1"`.

## Expected behavior

Each id appears once.

## Actual behavior

The id `dvh1` is declared twice (invalid HTML; references may point at the wrong element).

## Root cause

Not diagnosed yet.

## Fix

Not diagnosed yet.

## Seen again

2026-11-18: seen again in agent run: agent-configuration, task 2 (prototype), frontend agent.

2026-12-10: seen again in agent run: protection-settings, task 2, frontend-react (pre-existing at HEAD; `grep -c 'id="dvh1"'` gives 2).
