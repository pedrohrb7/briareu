# A leader CLI test failed once without a reproducible cause

- **Status:** Open
- **Reported:** 2026-11-12
- **Severity:** low
- **Environment:** local, `cargo test --locked`, Linux (flaky test)

## Steps to reproduce

Source: agent run, out-of-scope issue from the broken pipe fix.

1. Run the full suite: `cargo test --locked`.
2. On 2026-11-12 `crates/briareu-cli/tests/lead.rs` test `a_closed_stdin_leaves_the_orchestration_waiting_and_resumable` failed once at `lead.rs:860` (`assert_eq!(lead.wait_exit(), 0)`). It passed on rerun.

Not reproduced in about 120 stress runs (serial, under CPU load, whole file and full suite) on both HEAD and the working tree, so it is not attributed to the broken pipe fix.

## Expected behavior

The test passes on every run: the leader exits 0 after its stdin closes, leaving the orchestration waiting and resumable.

## Actual behavior

Once, `lead.wait_exit()` returned a value other than 0. No dump of the failing run was captured (exit code, stderr and seen lines are unknown). The stress logs are in a session scratchpad only, not in the repo.

## Root cause

Not diagnosed yet. The next failure must capture the exit code, stderr and the lines seen. A harness weakness noticed while reading: `Proc::start` never joins its stderr reader thread, so `lead.stderr()` can be read before stderr is drained. That would fail the stderr asserts, not line 860, so it is probably not this failure.

## Fix

Not diagnosed yet. Suggested first step: make the test print the exit code, stderr and seen lines when it fails, and join the stderr reader thread in `Proc`.
