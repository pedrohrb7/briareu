# Open Questions - Orquestra

## Open

### How do workers run commands that need approval (tests, builds) without skipping permissions?

- **Status:** open, blocks phase 1
- **Owner:** Pedro
- **Context:** Claude Code workers launch with `--permission-prompts none`, so anything outside `acceptEdits` (for example `npm test`) is denied and listed in the result's `permission_denials`. Workers that cannot run tests produce weaker diffs.
- **Options:**
  - Per-orchestration allowlist passed as `--allowedTools` rules (for example `Bash(npm test:*)`).
  - Route each prompt to the UI through `--permission-prompt-tool`, served by Orquestra's MCP server.
  - Opt-in `bypassPermissions` inside the worktree.
- **Leaning:** allowlist in phase 1, UI routing when the MCP server exists (phase 2).

### How are Rust event types shared with the TypeScript frontend?

- **Status:** open, blocks phase 1
- **Owner:** Pedro
- **Context:** canonical events and commands cross the Tauri bridge. Hand-written mirror types drift silently.
- **Options:**
  - `ts-rs` (derive, writes `.ts` files).
  - `tauri-specta` (types plus typed command bindings).
  - Hand-written types.
- **Leaning:** generated, never hand-maintained. `tauri-specta` if it supports Tauri 2.12 well, otherwise `ts-rs`.

### Which SQLite library?

- **Status:** open, blocks phase 1
- **Owner:** Pedro
- **Context:** the event log is append-heavy (many small inserts from up to 8 streams) and read in order for views and replay.
- **Options:**
  - `rusqlite`: synchronous, simple, one writer task with batched transactions.
  - `sqlx`: async, compile-time checked queries, heavier build.
- **Leaning:** `rusqlite` with a single writer task batching inserts every ~16 ms.

### Should the leader be a CLI (Claude Code + MCP) or a direct model API call?

- **Status:** open, decide before phase 2
- **Owner:** Pedro
- **Context:** a CLI leader reuses the user's subscription and is observed like any worker. A direct API call gives full control but needs an API key and duplicates agent-loop work.
- **Options:**
  - Claude Code with Orquestra's MCP server.
  - Direct Messages API call with tool use.
- **Leaning:** CLI, unless the `--bare` change below forces API keys anyway.

### How will Claude Code workers authenticate if `--bare` becomes the default for `-p`?

- **Status:** open, watch
- **Owner:** Pedro
- **Context:** the Claude Code docs say `--bare` will become the default for `-p`, and bare mode ignores subscription OAuth (only `ANTHROPIC_API_KEY` or `apiKeyHelper`). That would turn subscription use into per-token billing.
- **Options:**
  - Long-lived token from `claude setup-token`.
  - API key per worker, with cost tracking already in place.
  - A flag that opts out of bare mode, if one ships.
- **Leaning:** track Claude Code release notes; decide when the change is announced.

### How does the leader's MCP server reach the running app?

- **Status:** open, decide before phase 2
- **Owner:** Pedro
- **Context:** the leader is a separate process that must call into the orchestrator inside the app.
- **Options:**
  - Streamable HTTP MCP endpoint inside the app, bound to 127.0.0.1 with a per-run token, passed to the leader with `--mcp-config`.
  - stdio sidecar binary that forwards to the app over a local socket.
- **Leaning:** HTTP inside the app: one process, no sidecar to ship.

### Show a real terminal (PTY) per worker, or only the event stream?

- **Status:** open
- **Owner:** Pedro
- **Context:** workers run non-interactively (`-p`), so there is no TUI to show. The raw lines are already stored.
- **Options:**
  - Event stream plus a raw-lines view.
  - xterm.js over a PTY.
- **Leaning:** event stream plus raw lines; a PTY adds nothing for non-interactive runs.

### Merge always manual, or automatic when tests pass?

- **Status:** open, decide before phase 3
- **Owner:** Pedro
- **Options:**
  - Always manual.
  - Automatic when the worker's checks pass, with undo.
- **Leaning:** manual in v1.

### Playbooks as hand-edited YAML, or with a visual flow editor?

- **Status:** open, decide before phase 3
- **Owner:** Pedro
- **Leaning:** YAML first; a visual editor only if YAML proves painful.

### Final name and license

- **Status:** open
- **Owner:** Pedro
- **Context:** "Orquestra" is a codename, and `dev.orquestra.desktop` a placeholder bundle identifier. No license file exists yet.
- **Options:**
  - MIT.
  - Apache-2.0 (explicit patent grant).

## Resolved

### Direction after the validation

- **Decision:** proceed, focused on observable orchestration (the event log as the product).
- **Date:** 2026-11-07
- **Rationale:** the market is crowded and first-party tools keep absorbing parallel sessions, but no tool combines a live dependency graph, a Gantt and replay over one cross-provider log. The project's main goal (learning plus personal use) holds either way.
- **Promoted to:** `PRD.md` (Positioning).

### Repository structure

- **Decision:** Cargo workspace with a Tauri-free core crate (`crates/orquestra-core`), a headless CLI (`crates/orquestra-cli`), a thin Tauri shell (`src-tauri/`) and the React app in `src/`.
- **Date:** 2026-11-07
- **Rationale:** the core builds and tests without WebKit, and the CLI gives end-to-end tests without a GUI.
- **Promoted to:** `CONSTRAINTS.md`.

### Documentation language

- **Decision:** English.
- **Date:** 2026-11-07
- **Rationale:** easier outside contributions if the project is opened up.
- **Promoted to:** `CLAUDE.md`.

### How the brief reaches a worker

- **Decision:** on stdin, not as a command-line argument.
- **Date:** 2026-11-07
- **Rationale:** verified with Claude Code 2.1.319; avoids the Windows command-line length limit and shell quoting.
- **Promoted to:** `docs/concepts/agent-cli-contracts.md`.
