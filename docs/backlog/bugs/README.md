# Bug backlog

Confirmed bugs that need fixing, one file per bug.

- File name: `YYYY-MM-DD-short-slug.md` (date the bug was reported, slug is a few words describing it).
- Start every new entry from `TEMPLATE.md`.
- Update `Status` in place as the bug moves through `Open` -> `In progress` -> `Fixed` (link the fix) or `Won't fix` (say why). Don't delete resolved entries - they're a record.
- Reproduce the bug end-to-end before writing the entry; a bug report without real repro steps isn't actionable.
- Keep the index below in sync whenever an entry is created or its status changes.

## Index

| Entry | Severity | Status |
| --- | --- | --- |
| [The CLI reports an error when its output is piped into a command that stops reading](2026-11-08-cli-broken-pipe-error.md) | low | Fixed |
| [The board's sideways scrollbar is drawn over the overlaying inspector](2026-11-09-board-scrollbar-over-inspector.md) | low | Fixed |
| [The cancel orchestration dialog puts the whole goal in its title](2026-11-09-cancel-dialog-title-whole-goal.md) | medium | Fixed |
| [Succeeded, failed and interrupted dots have the same shape](2026-11-09-dot-shapes-not-distinct.md) | medium | Fixed |
| [The remove control of a command chip covers the end of the command](2026-11-10-command-chip-remove-covers-text.md) | low | Fixed |
| [The leader calls its tools without the MCP prefix because the brief names them that way](2026-11-10-leader-prompt-unprefixed-tool-names.md) | low | Open (after v1) |
| [A worker in bypass mode writes files outside its worktree](2026-11-10-bypass-worker-writes-outside-worktree.md) | medium | Fixed |
| [Cancelled and queued dots have the same shape](2026-11-12-cancelled-queued-dots-same-shape.md) | medium | Fixed |
| [An agent loses its MCP session after five idle minutes and can no longer call Orquestra's tools](2026-11-09-mcp-session-idle-timeout.md) | high | Fixed |
| [A leader CLI test failed once without a reproducible cause](2026-11-12-leader-cli-test-flaky-closed-stdin.md) | low | Open |
| [Cards covered by the overlaying inspector stay in the tab order](2026-11-12-overlay-inspector-covered-cards-focusable.md) | low | Fixed |
| [Core tests panic when the bypass sandbox tools (bubblewrap, socat) are missing](2026-11-14-core-tests-need-socat.md) | low | Open |
| [A leader CLI test timed out once in a full run](2026-11-16-lead-json-orchestration-test-flaky-timeout.md) | low | Open |
| [The MCP server shutdown test found the port still open once](2026-11-16-mcp-shutdown-test-flaky-port-open.md) | low | Open |
| [A standalone sleep rejected by Claude Code stops the worker as guard_bypassed](2026-11-16-standalone-sleep-stops-worker-as-guard-bypassed.md) | high | Fixed (2026-11-16) |
| [The orchestration temp folder is left behind after a worker fails with cli_too_old](2026-11-16-orchestration-temp-owner-left-after-cli-too-old.md) | low | Open |
| [The running mockup declares the id dvh1 twice](2026-11-16-running-mockup-duplicate-id-dvh1.md) | low | Open |
| [A runner test for a background child failed once under load](2026-11-18-background-child-runner-test-flaky-under-load.md) | low | Open |
| [The board mockup references the id ins-title but no element has it](2026-12-10-board-mockup-aria-ref-ins-title-missing.md) | low | Open |
| [With "allow git remotes" on, git fetch, clone, push and submodule can change the user's repository](2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md) | high | Open |
| [Sandbox placeholder files show up in the worktree's git status](2026-12-10-sandbox-placeholder-files-in-worktree-git-status.md) | medium | Open |
