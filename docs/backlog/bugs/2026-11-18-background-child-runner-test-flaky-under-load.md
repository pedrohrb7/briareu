# A runner test for a background child failed once under load

- **Status:** Open
- **Reported:** 2026-11-18
- **Severity:** low
- **Environment:** local, `cargo test --locked`

## Steps to reproduce

Source: agent run: agent-configuration, task 6, backend-rust / test-runner.

1. Run the full suite under load: `cargo test --locked`.
2. `runner::tests::a_background_child_cannot_hold_the_run_open_and_is_killed` (`crates/briareu-core/src/runner/tests.rs`) failed once. It passed in the gate and alone (0.86 s).

## Expected behavior

The test passes regardless of machine load.

## Actual behavior

Failed once under load. No dump of the failing run was captured.

## Root cause

Not diagnosed yet.

## Fix

Not diagnosed yet.
