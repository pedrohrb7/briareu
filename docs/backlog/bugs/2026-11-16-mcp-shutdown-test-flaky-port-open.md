# The MCP server shutdown test found the port still open once

- **Status:** Open
- **Reported:** 2026-11-16
- **Severity:** low
- **Environment:** local, `cargo test --locked`

## Steps to reproduce

Source: agent run: apply-to-my-folder, task 13, test-runner.

1. Run the full suite: `cargo test --locked`.
2. `mcp::tests::the_server_binds_loopback_and_shutdown_leaves_no_listener_and_ends_waits` failed once because the port was still open after shutdown. It passed on rerun.

## Expected behavior

After shutdown the loopback port has no listener.

## Actual behavior

Once, the port was still open after shutdown. No dump of the failing run was captured.

## Root cause

Not diagnosed yet.

## Fix

Not diagnosed yet.
