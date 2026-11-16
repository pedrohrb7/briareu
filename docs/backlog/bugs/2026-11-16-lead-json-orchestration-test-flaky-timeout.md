# A leader CLI test timed out once in a full run

- **Status:** Open
- **Reported:** 2026-11-16
- **Severity:** low
- **Environment:** local, `cargo test --locked`

## Steps to reproduce

Source: agent run: apply-to-my-folder, task 11, test-runner.

1. Run the full suite: `cargo test --locked`.
2. `crates/briareu-cli/tests/lead.rs` test `lead_json_runs_a_whole_orchestration_from_creation_to_the_approval` timed out once. It passed on rerun.

Related to the open entry [2026-11-12-leader-cli-test-flaky-closed-stdin.md](2026-11-12-leader-cli-test-flaky-closed-stdin.md) (same file, same kind of flakiness, different test); the root cause may be shared.

## Expected behavior

The test passes on every run.

## Actual behavior

Timed out once in a full run. No dump of the failing run was captured.

## Root cause

Not diagnosed yet.

## Fix

Not diagnosed yet.
