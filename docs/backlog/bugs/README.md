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
| [The CLI reports an error when its output is piped into a command that stops reading](2026-11-08-cli-broken-pipe-error.md) | low | Open |
| [The board's sideways scrollbar is drawn over the overlaying inspector](2026-11-09-board-scrollbar-over-inspector.md) | low | Open |
| [An agent loses its MCP session after five idle minutes and can no longer call Orquestra's tools](2026-11-09-mcp-session-idle-timeout.md) | high | Fixed |
