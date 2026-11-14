# Core tests panic when the bypass sandbox tools (bubblewrap, socat) are missing

- **Status:** Open
- **Reported:** 2026-11-14
- **Severity:** low
- **Environment:** local dev machine without `socat` (`bwrap` present)
- **Source:** agent run: apply-to-my-folder, combined gate of tasks 27 and 28, test-runner (pre-existing, not caused by those tasks; registration approved by the user)

## Steps to reproduce

1. Uninstall `socat` (keep `bwrap`).
2. Run `cargo test --locked -p briareu-core --lib orchestrator::tests::workers_are_launched_with_the_orchestrations_settings`.

## Evidence

Both tests failed on two runs and pass once `socat` is installed:

- `orchestrator::tests::in_bypass_a_refused_push_is_denied_and_a_redirect_is_reported` (`crates/briareu-core/src/orchestrator/tests.rs:3115`)
- `orchestrator::tests::workers_are_launched_with_the_orchestrations_settings` (`crates/briareu-core/src/orchestrator/tests.rs:1376`)

Both panic with `BypassUnavailable "Needs bubblewrap and socat (missing: socat)"`.

## Expected behavior

Either the tests skip with a clear message when the sandbox tools are missing, or bubblewrap + socat are documented as a dev/CI prerequisite of the core test suite and checked up front, instead of an opaque panic mid-suite.

## Actual behavior

The tests panic with the `BypassUnavailable` error in the middle of the suite.

## Root cause

Not diagnosed yet. The tests launch workers in bypass mode, which needs the sandbox tools, and nothing checks for them first.

## Fix

Not fixed yet.
