# The orchestration temp folder is left behind after a worker fails with cli_too_old

- **Status:** Open
- **Reported:** 2026-11-16
- **Severity:** low
- **Environment:** local, real Claude Code

## Steps to reproduce

Source: agent run: apply-to-my-folder, task 16, backend-rust.

1. Run an orchestration whose worker fails with `cli_too_old`.
2. Look at `<temp root>/<orch8>/.owner`.

## Expected behavior

The temp folder is removed, as in normal runs.

## Actual behavior

`<temp root>/<orch8>/.owner` stays behind.

## Root cause

Not diagnosed yet.

## Fix

Not diagnosed yet.
