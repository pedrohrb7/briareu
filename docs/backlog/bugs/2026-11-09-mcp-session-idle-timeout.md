# An agent loses its MCP session after five idle minutes and can no longer call Orquestra's tools

> Written when the product was called Orquestra (codename); read it as Briareu.

- **Status:** Fixed
- **Reported:** 2026-11-09
- **Severity:** high
- **Environment:** local, desktop app on Linux (Xvfb) and any client of the core's MCP server; found with the fake agent, applies to every agent CLI that keeps one MCP session per process

## Steps to reproduce

1. Start a leader orchestration (the desktop app or `orquestra lead`); the leader proposes plan v1 and goes idle while the plan waits for the user.
2. Wait more than five minutes without approving or rejecting.
3. Send feedback on the plan (Send feedback), which wakes the leader with a `plan_rejected` notice.

## Expected behavior

The leader proposes plan v2 through `propose_plan`, and the user reviews it.

## Actual behavior

`propose_plan` fails with `HTTP 404: Not Found: Session not found` (leader log: a `tool_result` with `is_error: true`); no new plan arrives and the orchestration stays in Planning. The same happens to any agent whose MCP session sees no request for five minutes (a leader between turns, a worker that thinks for a long time before its next call).

## Root cause

The MCP server (`crates/orquestra-core/src/mcp/mod.rs`) used `LocalSessionManager::default()` from `rmcp` 3.9.0, whose `SessionConfig::keep_alive` closes a session after `DEFAULT_KEEP_ALIVE` (300 s) without a request. The agent process lives on with a session id the server no longer knows, and it does not start a new session. Progress notifications keep a session busy only while a call is open, so idle time between turns is not covered.

## Fix

Fixed on 2026-11-09 (commit "fix(core): MCP sessions live as long as their agent run"). `mcp/mod.rs` builds the session manager with no idle timeout, and a new axum layer behind the auth layer (`bind_session_to_run`) closes each session `session_close_grace` (5 s) after the run that opened it ends, so sessions never outlive their agent and the run's last "run ended" answers still reach it. Tests: `sessions_have_no_idle_timeout` and `a_run_keeps_its_session_until_its_token_is_revoked` (both fail without the fix). Checked in the real app: a leader idle for 370 s after proposing a plan proposed version 2 when the user sent feedback.
