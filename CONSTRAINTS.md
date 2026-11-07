# Constraints - Orquestra

## Technical

- Desktop app on Tauri 2 (2.12.x; 3.0 is still alpha), Rust core, React + TypeScript frontend.
- `crates/orquestra-core` must not depend on Tauri. The desktop shell (`src-tauri/`) only wires windows, commands and the event bridge.
- Workers are non-interactive CLI processes launched only through an adapter (`AgentAdapter`). Adding a CLI never touches the orchestrator or the UI.
- Every worker runs in its own git worktree on its own branch, never in the user's branch or working tree.
- Every stdout line of every worker is stored raw before it is parsed. Canonical events reference it, so runs can be re-parsed after an adapter fix.
- Claude Code workers always launch with `--setting-sources project`, `--strict-mcp-config`, an explicit `--tools` allowlist and an explicit `--permission-mode`. Without them, the user's global hooks, plugins, MCP servers and orchestration tools run inside workers (verified 2026-11-07).
- The leader agent acts only through Orquestra's MCP tools. It never launches processes itself.
- Performance floors: worker event to screen < 300 ms, >= 8 concurrent workers without UI lag, idle memory < 150 MB.
- Platforms: Linux, macOS and Windows. Development happens on Void Linux.

## Business

- Personal project of one developer, no deadlines. Each phase must be usable on its own.
- No paid services of our own. Workers use the CLIs' existing accounts and subscriptions.
- No code copied from Alethe (AGPL-3.0): it is a source of ideas only.

## Compliance and security

- Nothing is sent to Orquestra servers (there are none). The only data that leaves the machine is what each CLI already sends to its provider. No telemetry.
- The app never stores API keys or provider credentials; they stay in each CLI.
- Permission-skipping modes (`bypassPermissions` in Claude Code, `--sandbox danger-full-access` in Codex) require an explicit opt-in per orchestration and only ever apply inside worktrees.
- Tauri capabilities allow the frontend only the commands it needs (`src-tauri/capabilities/`).

## Explicitly not a constraint

- Claude Code as the leader: it is the default, not a requirement (see `OPEN_QUESTIONS.md`).
- YAML as the playbook format.
- The SQLite library (`rusqlite` or `sqlx`).
- The server monorepo template (`services/`, Docker, compose): it does not apply to a desktop app.
- The codename "Orquestra" and the bundle identifier `dev.orquestra.desktop`.

## See also

Unresolved decisions that may become constraints once settled: `OPEN_QUESTIONS.md`. What these constraints are in service of: `PRD.md`.
