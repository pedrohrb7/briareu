# Open Questions - Orquestra

## Open

### Which wire protocol connects the desktop app to a remote daemon?

- **Status:** open, decide before phase 2.5
- **Owner:** Pedro
- **Context:** in remote mode the core runs as `orquestra serve` on the server and the app connects over SSH (resolved below). Phase 1 defines the transport-independent API; this question is only about how its messages travel.
- **Options:**
  - JSON-RPC over the stdin/stdout of `ssh <host> orquestra attach`, a small bridge to the daemon's Unix socket. Uses the user's SSH config as is (jump hosts, agents), like git over SSH.
  - JSON-RPC over a Unix socket forwarded with `ssh -L` (stream-local forwarding), which some servers disable.
  - WebSocket on the server's localhost, forwarded with `ssh -L`.
- **Leaning:** the `ssh <host> orquestra attach` stdio bridge.

### How is the remote daemon started, kept alive and kept compatible with the app?

- **Status:** open, decide before phase 2.5
- **Owner:** Pedro
- **Context:** workers must survive the laptop disconnecting, so the daemon outlives SSH sessions. The app and the daemon can be different versions.
- **Options:**
  - A user service (systemd user unit, runit) installed by a command such as `orquestra serve --install`.
  - Started on demand by `orquestra attach` and detached.
  - A protocol version handshake on connect, refusing incompatible versions with a clear message.
- **Leaning:** start on demand plus an optional user service, and a version handshake from day one.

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

### Phase 1 product details left open by the spec

- **Decision:** the recommendations of `docs/specs/2026-11-07-phase-1-workers-design.md` (Open questions 6 to 11 and 13), accepted as a whole:
  1. The repository's own hooks (for example `post-checkout`) run during `git worktree add`, as they would for the user; a failing hook is a worktree error.
  2. Untracked, non-ignored files count as a dirty working tree (rule 4): they are missing from the base commit too.
  3. After a restart, queued workers also become `interrupted`, like running ones, so nothing starts spending on its own.
  4. Closing the app while workers run asks for confirmation, naming how many are running; confirming stops them (they become `interrupted`).
  5. No persisted drafts in phase 1: a new orchestration exists only in the form until Start.
  6. The board has five columns for the seven states: Queued, Running (`starting` and `running`), Succeeded, Failed, Stopped (`cancelled` and `interrupted`).
  7. Submodules are not initialized in worktrees; documented as a phase 1 limitation.
- **Date:** 2026-11-07
- **Rationale:** each favors the safe, predictable behavior for a first version (no unattended spending, no silently missing files, no data loss on close) and keeps phase 1 small. Each can be revisited in phase 3.
- **Promoted to:** `docs/plans/2026-11-07-phase-1-workers-plan.md` (addendum), the spec.

### How does Orquestra orchestrate agents on a remote server?

- **Decision:** the core runs as a daemon on the server (`orquestra serve`), owning that server's SQLite, worktrees and worker processes, and the desktop app connects to it through SSH. The daemon never listens on a network interface; it is reachable only through the user's SSH access. Remote mode is phase 2.5; phase 1 prepares for it with a transport-independent core API (PRD O17) and implements only the local transport.
- **Date:** 2026-11-07
- **Rationale:** workers keep running while the laptop sleeps, and reconnecting is a catch-up from the server's event log, which the log design already supports. SSH reuses the user's keys and config, so there are no open ports and no new authentication system. Rejected: launching workers through `ssh host claude ...` from a local core (workers die with the connection, and the laptop must stay on), and a web UI served by the server (leaves the desktop model, needs its own authentication).
- **Promoted to:** `PRD.md` (O17, O18), `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

### How do workers run commands that need approval (tests, builds) without skipping permissions?

- **Decision:** a command allowlist per orchestration, passed to Claude Code as `--allowedTools` rules (for example `Bash(npm test:*)`). Anything else that would prompt is denied and shown on the worker's card. Approving prompts live from the UI (through `--permission-prompt-tool` on Orquestra's MCP server) comes in phase 2, with the MCP server.
- **Date:** 2026-11-07
- **Rationale:** verified with Claude Code 2.1.319: a command matching a rule runs; one outside the rules is denied immediately without blocking the run. The denial comes back three ways: a `tool_result` with `is_error: true`, a `tool_result_meta` entry with `permission_decision.decision: "reject"`, and an entry in the result's `permission_denials` with the command (fixture `permission_denied.jsonl`). Read-only commands such as `git status` and `ls` are allowed without a rule. A live approval UI would pull the MCP server into phase 1; `bypassPermissions` would let a worker do anything on the machine, not only in its worktree.
- **Promoted to:** `CONSTRAINTS.md`, `docs/plans/2026-11-07-phase-1-workers-plan.md` (rules 9a and 20), `docs/concepts/agent-cli-contracts.md`.

### How are Rust event types shared with the TypeScript frontend?

- **Decision:** `ts-rs` generates TypeScript for every type that crosses the bridge, into a generated folder in `src/` that is committed and never edited by hand. One hand-written module, `src/lib/bridge.ts`, wraps `invoke` and `listen` with those types; nothing else in the frontend calls Tauri directly. CI regenerates the types and fails when the committed files differ.
- **Date:** 2026-11-07
- **Rationale:** `ts-rs` 12.0.1 is stable and widely used; `tauri-specta` (2.0.0-rc.26, on `specta` 2.0.0-rc.28) has been a release candidate for about two years. Verified that `ts-rs` renders the canonical events correctly: the `kind`-tagged union, the `completed` variant wrapping `RunResult`, and `serde_json::Value` (feature `serde-json-impl`). Gotcha: `u64` becomes `bigint` in TypeScript while JSON delivers a `number`, so `u64` must map to `number` (token counts stay far below 2^53). Handled once for every type with `TS_RS_LARGE_INT = "number"` in `.cargo/config.toml` (verified, phase 1 step 2).
- **Promoted to:** `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

### Which SQLite library?

- **Decision:** `rusqlite` with the `bundled` feature, migrations with `rusqlite_migration`. One writer thread owns the write connection and commits batched inserts (about every 16 ms); readers use separate connections; the database runs in WAL mode.
- **Date:** 2026-11-07
- **Rationale:** the event log is append-heavy with few distinct queries, so `sqlx`'s compile-time checked queries add little, while its async runtime coupling, offline query cache in CI and heavier build cost every change. A bundled SQLite is the same version on Linux, macOS and Windows. Versions at decision time: `rusqlite` 0.41.1, `rusqlite_migration` 2.6.0.
- **Promoted to:** `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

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
