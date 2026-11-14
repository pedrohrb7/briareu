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
| [A worker in bypass mode writes files outside its worktree](2026-11-10-bypass-worker-writes-outside-worktree.md) | medium | Open |
| [Cancelled and queued dots have the same shape](2026-11-12-cancelled-queued-dots-same-shape.md) | medium | Fixed |
| [An agent loses its MCP session after five idle minutes and can no longer call Orquestra's tools](2026-11-09-mcp-session-idle-timeout.md) | high | Fixed |
| [A leader CLI test failed once without a reproducible cause](2026-11-12-leader-cli-test-flaky-closed-stdin.md) | low | Open |
| [Cards covered by the overlaying inspector stay in the tab order](2026-11-12-overlay-inspector-covered-cards-focusable.md) | low | Fixed |
| [Core tests panic when the bypass sandbox tools (bubblewrap, socat) are missing](2026-11-14-core-tests-need-socat.md) | low | Open |
