# A standalone sleep rejected by Claude Code stops the worker as guard_bypassed

- **Status:** Open
- **Reported:** 2026-11-16
- **Severity:** high
- **Environment:** local, real Claude Code 2.1.325

## Steps to reproduce

Source: agent run: apply-to-my-folder, task 16, backend-rust.

1. Run a worker (Claude Code 2.1.325) that issues a standalone `sleep N` Bash call.
2. Claude Code rejects it with a `<tool_use_error>` result before any hook runs.
3. Evidence: worker 047644ae log lines 9-13; `crates/briareu-core/src/runner.rs` ToolResult arm (~598-605).

## Expected behavior

The rejected call is recognized as not executed and the worker keeps running.

## Actual behavior

The observer treats the result as an unseen Bash result and stops the worker as `guard_bypassed` (exit 143).

## Root cause

The observer treats any Bash result without a prior hook sighting as a guard bypass, but a call rejected by Claude Code never reaches the hook.

## Fix

Not done. Idea: treat a result with is_error and a `<tool_use_error>` prefix as not executed.
