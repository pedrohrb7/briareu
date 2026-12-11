# Constraints - Briareu

## Technical

- Desktop app on Tauri 2 (2.12.x; 3.0 is still alpha), Rust core, React + TypeScript frontend.
- `crates/briareu-core` must not depend on Tauri. The desktop shell (`src-tauri/`) only wires windows, commands and the event bridge.
- Workers are non-interactive CLI processes launched only through an adapter (`AgentAdapter`). Adding a CLI never touches the orchestrator or the UI.
- Every worker runs in its own git worktree on its own branch, never in the user's branch or working tree.
- Every process that runs workers (the desktop app, `briareu run`, later the service) stops them on every way it can end that can be caught: a confirmed quit, Ctrl-C, SIGTERM, SIGHUP. A worker never outlives its process silently; after an uncatchable end (SIGKILL, power loss) the next start stops leftovers and marks them `interrupted`.
- Every stdout line of every worker is stored raw before it is parsed. Canonical events reference it, so runs can be re-parsed after an adapter fix.
- Briareu never pushes and never commits on the user's branch, with one exception: the first commit of a folder that has none (running `git init` first when needed), made only on the user's explicit action, with the identity the user confirms for that commit. Accepted work reaches the user's folder only through Apply, as uncommitted changes, and never overwrites the user's uncommitted work. Agents' git commands that reach beyond their folder are denied by default, in every permission mode, unless the orchestration's git guard setting allows them (`docs/features/protection-settings/plan.md`, rule 3).
- Fixed rules of agent configuration (`docs/features/agent-configuration/plan.md`, rules 1 to 3): every worker runs in its own git worktree, in either configuration source; Briareu's MCP server is connected to every leader and every leader-mode worker in either source, and a user MCP server never takes its place (a manual worker has no Briareu tools in either source; a user rule that hides Briareu's tools fails the agent at start as `briareu_tools_hidden`); Briareu writes in the user's folder only through Apply, Undo and the first commit of a plain folder.
- Claude Code agents launch in one of two configuration sources, chosen per orchestration for the leader and for the workers. Isolated (the default, and today's behavior) always launches with `--setting-sources project`, `--strict-mcp-config`, an explicit `--tools` allowlist and an explicit `--permission-mode`: without them, the user's global hooks, plugins, MCP servers and orchestration tools run inside agents (verified 2026-11-07). Mine, the allowed exception, launches with `--setting-sources=user,project,local` and no `--strict-mcp-config`, loads the user's settings, MCP servers and the CLI's terminal tools, with the same permissions as the user's terminal. It keeps an explicit `--tools` list (`mine_tools(role)`), denies the CLI's orchestration tools by rule, refuses subagents that ask for their own worktree, and sets `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (process and `--settings` env). None of these relax the Isolated flags, which stay mandatory for Isolated. In both, the explicit permission mode, the git guard and the sandbox are the Briareu defaults, and each protection is a per-orchestration setting (`docs/features/protection-settings/plan.md`, rules 3 to 11); the permission mode **From your settings** is offered only for a role whose source is Mine. Reference: `docs/features/agent-configuration/plan.md` (rules 4 to 17).
- By default (the permission mode **The orchestration's allowlist**), commands a worker may run beyond its edit permissions come only from the orchestration's allowlist (Claude Code `--allowedTools` rules); with Mine, the user's own permission rules add to it. The mode is a per-orchestration setting (`docs/features/protection-settings/plan.md`, rule 9). Anything that would prompt is denied and listed, never silently approved, never a prompt that waits (rule 11).
- Every type that crosses the Tauri bridge is generated with `ts-rs` into committed files that are never edited by hand. The frontend calls Tauri only through `src/lib/bridge.ts`.
- Local state lives in SQLite through `rusqlite` with the bundled SQLite, written by a single writer thread, in WAL mode.
- By default (the setting **The CLI's own orchestration tools** at its Briareu default, Off), the leader agent acts only through Briareu's MCP tools and never launches processes itself. When the user turns that setting on for an orchestration, the CLI's own orchestration tools (its worktrees, background agents, scheduled runs, messaging between sessions, workflows) become available to every agent of it, the leader included, with the warning that what they start is not on the board, not stopped by Cancel or quitting Briareu, and not counted in cost (`docs/features/protection-settings/plan.md`, rules 2 and 10). The leader keeps Briareu's MCP server, its fixed `acceptEdits` permission mode and its explicit `--tools` list, which only gains those orchestration tools; its own tools stay read-only (no editing or shell tools until [Leader with editing tools](docs/features/leader-editing/plan.md)), and Briareu's own tools remain its way of delegating work.
- Every interface (desktop, TUI, web, CLI) reaches the core only through its transport-independent API (commands plus an event stream resumable by sequence number). In-process shortcuts would break remote mode and multi-client use.
- Performance floors: worker event to screen < 300 ms, >= 8 concurrent workers without UI lag, idle memory < 150 MB.
- Platforms: Linux, macOS and Windows. Development happens on Void Linux.
- No network dependency of Briareu's own: no call to any external service for any feature, no assets from a CDN (fonts, scripts and styles are bundled; the CSP already blocks remote content), no download at first run. The leader and the workers are agents behind adapters, so local-model agents can fill either role.
- Installation is one installer per OS or one self-contained binary. The desktop app starts what it needs (from phase 2.5, the core service) by itself, without admin rights or a separate setup. Runtime prerequisites are limited to git and the agent CLIs (and the system WebView on Linux).

## Business

- Personal project of one developer, no deadlines. Each phase must be usable on its own.
- No paid services of our own. Workers use the CLIs' existing accounts and subscriptions.
- No code copied from Alethe (AGPL-3.0): it is a source of ideas only.

## Compliance and security

- Nothing is sent to Briareu servers (there are none). The only data that leaves the machine is what each CLI already sends to its provider. No telemetry.
- The app never stores API keys or provider credentials; they stay in each CLI.
- Permission-skipping modes (`bypassPermissions` in Claude Code, `--sandbox danger-full-access` in Codex) require an explicit opt-in per orchestration. They apply inside worktrees only while Briareu's sandbox is on; with the sandbox off, an agent can write wherever the OS user can (`docs/features/protection-settings/plan.md`, rule 7).
- Tauri capabilities allow the frontend only the commands it needs (`src-tauri/capabilities/`).
- Agent output, tool results and file names are untrusted text. Every terminal-facing view (the CLI today, the TUI later) escapes control characters, C1 controls and Unicode bidirectional overrides before printing; JSON output relies on JSON escaping.
- The core service never listens on a non-loopback interface. Native clients reach it through a Unix socket (named pipe on Windows), remote ones only through the user's own SSH access. The optional web server binds to loopback only, requires a token created at each start and checks the request origin; from another machine it is reached through an SSH tunnel. The service runs with the user's permissions.

## Explicitly not a constraint

- Claude Code as the leader: it is the default, not a requirement (see `OPEN_QUESTIONS.md`).
- YAML as the playbook format.
- The server monorepo template (`services/`, Docker, compose): it does not apply to a desktop app.

## See also

Unresolved decisions that may become constraints once settled: `OPEN_QUESTIONS.md`. What these constraints are in service of: `PRD.md`.
