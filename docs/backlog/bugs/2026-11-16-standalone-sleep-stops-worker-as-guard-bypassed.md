# A standalone sleep rejected by Claude Code stops the worker as guard_bypassed

- **Status:** Fixed (2026-11-16)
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

In `crates/briareu-core/src/runner.rs`, the `StreamWatch::inspect` ToolResult arm sent every non-denied Bash result to the guard observation, and a call with no hook record (`Seen::Unseen`) stopped the worker as `guard_bypassed`. Claude Code 2.1.325 rejects a standalone `sleep N` before the PreToolUse hook runs (tool_result `is_error`, content `<tool_use_error>Blocked: standalone sleep 30. ...</tool_use_error>`, `tool_use_result` "Error: Blocked: ..."), so the hook never saw the call and the worker was wrongly stopped (exit 143).

## Fix

The Claude Code parser flags a pre-execution block (`StreamParser::pre_execution_blocks()`, `is_pre_execution_block` in `adapter/claude_code.rs`) only when `is_error` is true, the trimmed content is exactly the `<tool_use_error>Blocked:...</tool_use_error>` envelope, and the line's `tool_use_result` is the string `"Error: " + body`. The runner skips `guard_bypassed` only for those call ids. Everything else unseen or refused still stops the worker (fail closed; `InputValidationError` is deliberately not exempt, no recording). Decided by the user after code and security review.

Changed files:
- `crates/briareu-core/src/runner.rs`
- `crates/briareu-core/src/adapter/mod.rs`
- `crates/briareu-core/src/adapter/claude_code.rs`
- `crates/briareu-core/src/runner/tests.rs`
- `crates/briareu-core/tests/fixtures/claude_code/standalone_sleep_blocked.jsonl` (new, complete real recording, Claude Code 2.1.325)

## Regression test

- `runner::tests::a_bash_call_claude_code_blocked_before_any_hook_does_not_stop_the_worker` (asserts Succeeded and no GuardBypassed record).
- Negative tests: `a_blocked_marker_in_a_successful_bash_output_still_stops_the_worker`, `a_failed_bash_whose_output_only_contains_a_blocked_marker_still_stops_the_worker`, `a_wrapped_error_of_an_unknown_kind_still_stops_the_worker`.
- Adapter unit tests for the flag.

## Verification

Reproduced with real Claude Code 2.1.325 (haiku) before the fix (worker failed `guard_bypassed`, exit 143) and after it (worker succeeded, exit 0).
