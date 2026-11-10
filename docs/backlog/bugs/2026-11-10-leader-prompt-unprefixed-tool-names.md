# The leader calls its tools without the MCP prefix because the brief names them that way

- **Status:** Open (planned for after v1)
- **Reported:** 2026-11-10
- **Severity:** low
- **Environment:** local, desktop app, leader mode, leader on Claude Code 2.1.321 with `claude-opus-5-5`; orchestration `8249fe0c` ("create a CRUD of a to do list with react and vite, simple and clean")

## Steps to reproduce

Observed in a recorded end-to-end run; not re-run before filing.

1. In the desktop app, start a leader-mode orchestration on an empty repository with the leader on Opus 5.5.
2. Let the leader read the repository and propose its plan.
3. Read the leader's raw lines (`raw_lines` of the leader worker, lines 13 to 16).

## Expected behavior

The leader's first plan call goes to `mcp__briareu__propose_plan` and succeeds.

## Actual behavior

The leader first calls a tool named `propose_plan`, which does not exist, and gets `<tool_use_error>Error: No such tool available: propose_plan</tool_use_error>`. It then retries with `mcp__briareu__propose_plan`, which succeeds. Each wrong call costs a full model turn on the leader's model: here about 1.6k cache-write tokens on Opus, plus the repeated plan in the output. The same mistake can happen with any of the leader's tools, on every run.

The earlier run `b4fb8680` (leader on Haiku 5.5) did not make the mistake, so it depends on the model, but the brief invites it.

## Root cause

The leader brief built by `leader_brief` in `crates/briareu-core/src/orchestrator/leader/prompts.rs` names the tools by their short names only: `propose_plan`, `ask_user`, `read_result`, `accept_result`, `run_checks`, `cancel_worker`, `answer_worker`, `submit_summary` (the tools section and the numbered steps, see `crates/briareu-core/tests/snapshots/prompts/leader_brief.txt`, lines 18 to 44). Claude Code exposes them as `mcp__briareu__<name>`, so the model sometimes calls the short name literally. The worker footer has the same pattern with `ask_leader` (`worker_footer.txt`).

## Fix

Not fixed yet. Direction: name each tool by its full callable name in the leader brief and the worker footer (or state once that every Briareu tool is called as `mcp__briareu__<name>`), taking the prefix from the adapter's MCP server name instead of hard-coding it, and update the prompt snapshots.
