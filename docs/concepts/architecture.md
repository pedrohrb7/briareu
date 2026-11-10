# Architecture

How Briareu fits together. What exists today is marked **built**; the rest is the target design, refined by each phase's spec.

## Shape

```
+--------------------------------------------------------------+
| Desktop app (one process)                                    |
|                                                              |
|  React UI (src/)  <-- Tauri channel / commands -->  Tauri    |
|   board, worker panel, activity, plan and           shell    |
|   final review, merge, graph [built]          (src-tauri/)   |
|   timeline, diff review                              |       |
|                           briareu-core (crates/)     v       |
|   +------------------------------------------------------+   |
|   | api: commands + resumable event stream       [built] |   |
|   | orchestrator: orchestrations, tasks, queue   [built] |   |
|   |   leader conductor: plans, inbox, checks     [built] |   |
|   | runner: spawns agents, reads stdout/stderr   [built] |   |
|   | adapters: launch spec + line parser per CLI  [built] |   |
|   | event log: raw lines + log entries (SQLite)  [built] |   |
|   | git: worktrees, changed files, merges        [built] |   |
|   | mcp: leader and worker tools (HTTP)          [built] |   |
|   | budgets                                              |   |
|   +------------------------------------------------------+   |
+-----------|-------------------------------|------------------+
            | spawn, stdin brief            | spawn, stream-json stdin
            v                               v
   worker CLIs in worktrees           leader CLI (Claude Code)
   claude -p ..., codex exec ...            |
            |  MCP over 127.0.0.1 (ask_leader; leader tools) back to the core
```

The orchestrator is the only place where state changes. The UI (through Tauri commands) and the leader (through MCP tools) are both clients of it, so every action is recorded and shows up in every view.

## Crates

- **`briareu-core`** (**built**: events, adapter trait, Claude Code adapter, store, git, runner, orchestrator, price table and the public API `briareu_core::api` in phase 1; the leader conductor in `orchestrator/leader/` and the MCP server in `mcp/` in phase 2a). No Tauri dependency, so it builds and tests anywhere, including CI runners without WebKit. Only `api`, `adapter` and `event` are public; everything else is crate-private.
- **`briareu-cli`** (**built**: `briareu run`, `lead`, `resume`, `list`, `show`, `log`, `replay`). Headless entry point on the same API and data directory as the app; also how the core gets end-to-end tests.
- **`briareu-fake-agent`** (**built**, tests only, never shipped). Stands in for an agent CLI: replays recorded streams with delays, hangs, exits with a code, writes files and commits, prints long or invalid lines, and plays scripted multi-turn sessions with an MCP client and `--resume`.
- **`src-tauri`** (**built**). Window setup, six Tauri commands (`api_call`, `api_subscribe`, `api_unsubscribe`, `pick_directory`, `notify_user` for system notifications, `set_window_theme` for the window frame), the quit confirmation (it counts a running leader), and a clean shutdown on quit and on SIGTERM, SIGINT and SIGHUP.

## Event log

The log is the product: every view, total and replay is computed from it.

1. The runner reads each worker's stdout line by line and stores the **raw line** first, with a per-worker sequence number.
2. The worker's adapter parser turns the line into zero or more **canonical events** (`AgentEvent`, see `crates/briareu-core/src/event.rs`). Each event references the raw line it came from.
3. A line that fails to parse is stored as a parse error with the raw line. It never stops the run. Since raw lines are kept, a run can be re-parsed after the adapter is fixed.
4. The runner adds lifecycle records that adapters cannot see: spawned (pid), stderr output, exit code, cancellation.
5. Entries go to the UI through one subscription that catches up from a cursor, then follows live; the writer commits in batches (about every 16 ms) and the store applies updates once per frame, which keeps up with 8 parallel streams.

Canonical event kinds (**built**): `session_started`, `message`, `tool_call`, `command`, `tool_result`, `file_changed`, `usage`, `permission_denied`, `error`, `completed`. `completed` carries the run's `permission_denials` (tool, summary, input). Three rules matter for consumers:

- **`usage` is a live estimate.** Claude Code repeats and grows the usage of one model call across lines, so consumers keep the latest `usage` per `message_id`. The authoritative totals and cost are in `completed`.
- **`permission_denied` is the live signal, `completed.permission_denials` the record.** Both describe the same denials; count them from one or the other, never both.
- **`file_changed` is a hint.** A shell command can write files without any structured trace (verified: `printf ... > hello.txt` produced no file event). The worktree's git status is the source of truth for what changed.

Each canonical event and each runner record is stored as one log entry (**built**, `crates/briareu-core/src/log.rs`):

```rust
struct LogEntry {
    id: u64,                   // global cursor: commit order, never reused
    orchestration_id: OrchestrationId,
    worker_id: WorkerId,
    seq: u64,                  // per worker, 1-based, gapless
    ts: u64,                   // Unix milliseconds
    raw_line_seq: Option<u64>, // the raw stdout line it came from, if any
    body: EntryBody,           // Agent { event } | Runner { record } | Orchestrator { record }
}
```

Runner records cover what adapters cannot see: `state_changed`, `spawned`, `stderr`, `parse_error`, `cancel_requested`, `exited`, `changed_files`, `changed_files_error`, `orphan_terminated`, `orphan_unverified`, `internal_error`. Orchestrator records (phase 2a) cover the conductor's side, in the leader row's log for orchestration-level ones and in the worker's log for subtask-level ones: stage changes, what the leader was told, plans (proposed, refused, edited, approved, rejected), questions, messages, accepted results and merge conflicts, checks, the summary and the review decision, clean-up and the merge into the user's branch (`OrchestratorRecord` in `crates/briareu-core/src/log.rs`). Every change to a row the UI shows (orchestration, worker) is written together with a log entry, so following the log from a cursor is enough to stay current. Entries larger than 16 KiB reach the UI cut, with `truncated` set; `get_log_entry` and `get_raw_line` return the full content.

## Storage

SQLite through `rusqlite` with the bundled SQLite (decided 2026-11-07), so every platform runs the same SQLite version (**built**).

- **Tables:** `orchestrations`, `tasks`, `workers`, `raw_lines` (exact bytes, stored before parsing) and `events` (the log entries), plus for leader orchestrations (migration 0002) `plan_versions`, `questions`, `leader_inbox`, `checks` and `review_summaries`. Schema in `crates/briareu-core/src/store/migrations/`.
- **One writer.** A dedicated thread owns the only write connection. The runner and orchestrator send it records over a channel; it commits them in batched transactions (about every 16 ms), which keeps up with 8 streams without one transaction per line.
- **Many readers.** Views and replay read through separate connections; WAL mode lets them read while the writer commits.
- **Migrations** with `rusqlite_migration`, embedded in the binary and applied at startup, after a backup of the database.
- **One process per data directory**, enforced with a lock file; a second app or CLI on the same directory gets a clear "in use" error.
- **Recovery at startup:** workers left `starting` or `running` by a crash become `interrupted`; on Linux a leftover process whose working directory is the worker's worktree is stopped.

## Bridge to the UI

- Every Rust type that crosses the Tauri bridge derives `ts_rs::TS`, and `ts-rs` writes the matching TypeScript into `src/bindings/`. Those files are committed and never edited by hand; CI regenerates them and fails on any difference.
- `u64` fields become `number`: JSON carries them as numbers, while `ts-rs` would otherwise declare `bigint`. Set once for every type with `TS_RS_LARGE_INT = "number"` in `.cargo/config.toml`, next to `TS_RS_EXPORT_DIR = "src/bindings"` (**built**).
- `src/lib/bridge.ts` is the only frontend module that imports `@tauri-apps/*` (enforced by ESLint): it implements the `Transport` interface of `src/lib/transport.ts` with `invoke` and a Tauri `Channel`, typed with the generated types. Everything else talks to the app store (`src/lib/appStore.ts`), which receives the transport by injection, so tests use a fake one and the phase 2.5 web UI can use a WebSocket one (**built**).
- The API has 22 methods and one subscription that catches up from a cursor and then follows live (**built**). Phase 1: `app_info`, `preflight_repository`, `create_orchestration`, `list_orchestrations`, `get_orchestration`, `get_worker_log`, `get_log_entry`, `get_raw_lines`, `get_raw_line`, `cancel_worker`. Phase 2a: `create_leader_orchestration`, `get_plan_version`, `approve_plan`, `reject_plan`, `answer_question`, `send_leader_message`, `approve_result`, `request_changes`, `get_merge_status`, `merge_into_base`, `restart_leader`, `cancel_orchestration` (`ApiRequest` in `crates/briareu-core/src/api/dispatch.rs`).

## Workers

- One worker = one subtask run = one CLI process in its own git worktree, on a branch created from the orchestration's base commit. The user's branch and working tree are never touched.
- The adapter builds the launch (`LaunchSpec`: program, args, working directory, stdin). The brief goes on stdin.
- Claude Code workers are isolated from the user's global configuration: `--setting-sources project`, `--strict-mcp-config`, `--tools Read,Edit,Write,Glob,Grep,Bash`, an explicit `--permission-mode`, and `--permission-prompts none` (anything that would prompt is denied and listed in the result). Rationale and verification: `agent-cli-contracts.md`.
- Commands beyond edits come from the orchestration's allowlist, passed as `--allowedTools` rules (phase 1). Live approval from the UI through `--permission-prompt-tool` could use the MCP server built in phase 2a; it is not planned yet.
- Cancellation is generic (terminate the process group, then kill it after a grace period), so adapters do not implement it. Quitting the app, Ctrl-C in the CLI and SIGTERM to either stop every worker the same way; they end `interrupted` (**built**).
- What changed is computed from git after the worker ends (the worktree's status against the base commit), not from the agent's file events (**built**).

## Leader (phase 2a)

Product rules: `docs/plans/2026-11-08-phase-2a-leader-plan.md`; design: `docs/specs/2026-11-08-phase-2a-leader-design.md`. **Built** in the core, the CLI and the desktop app.

- **Conductor.** `orchestrator/leader/` runs a leader orchestration: it starts the leader as one long Claude Code session (`--input-format=stream-json`, only the read-only `Read`, `Glob` and `Grep` built-in tools plus `--allowedTools=mcp__briareu`), writes everything the leader must know to its stdin as notices from an inbox (worker finished, plan approved, user message, ...), and dispatches the approved subtasks itself: a subtask starts once its dependencies are accepted into the orchestration branch. The leader never spawns processes.
- **Orchestration branch.** `briareu/<goal slug>-<short id>`, checked out in `<data>/worktrees/<short id>/_orchestration`. Workers branch from it; an accepted result is merged into it; the leader's checks run there. Approving the final result removes the worker and orchestration worktrees and keeps the branch, which the user can merge into their own branch (`merge_into_base`).
- **MCP server.** `mcp/` is a Streamable HTTP endpoint (`rmcp` on `axum`) inside the core, bound to 127.0.0.1 on an OS-chosen port, serving the server `briareu` at `/mcp`. Each agent run gets its own bearer token, passed through a generated `--mcp-config` file; any `Origin` header is refused. Tools are per role:

| Role | Tool | Effect |
| --- | --- | --- |
| Leader | `get_status` | Phase, plan (each subtask's title, provider, model, dependencies and state; briefs on request), open questions, running checks, branch and concurrency |
| Leader | `propose_plan` | The full plan or a replan (subtasks, briefs, dependencies) for the user's approval; the decision arrives later as a notice |
| Leader | `ask_user` | A question to the user; the answer arrives later as a notice |
| Leader | `answer_worker` | Answers a worker's question |
| Leader | `read_result` | A finished worker's final message, changed files and diff stats, or one file's diff |
| Leader | `accept_result` | Merges a succeeded worker's branch into the orchestration branch |
| Leader | `cancel_worker` | Cancels a running worker, with the reason |
| Leader | `run_checks` | Runs allowlisted commands in the orchestration worktree; results arrive later as a notice |
| Leader | `submit_summary` | The final summary for the user's review: what each subtask did, the checks, known issues, a verdict (`ready`, `ready_with_issues`, `not_ready`) and a recommendation; Briareu adds the files changed on the branch with their line counts |
| Worker | `ask_leader` | A question to the leader; the call blocks until the answer, kept alive with progress notifications |

The same server can later answer worker permission prompts through `--permission-prompt-tool`, and offer context providers' tools (`context-providers.md`).

## Service and clients (phase 2.5)

Decided 2026-11-07: the core runs as a service (`briareu serve`), locally and on the user's servers, and every interface is a client of it: the desktop app, a terminal UI (TUI), a web UI and the CLI. Until then the core runs inside the desktop app (or the `briareu` CLI); phase 2.5 moves it into the service without changing the API.

```
laptop                                          server (VPS), or the laptop itself
+----------------------+                        +------------------------------------+
| desktop app (Tauri)  |--+                     | briareu serve (core service)       |
+----------------------+  |  Unix socket        |   orchestrator, runner, SQLite,    |
| TUI (terminal)       |--+-- (local) --------->|   worktrees, worker CLIs           |
+----------------------+  |  or SSH relay       |                                    |
| CLI                  |--+  (remote)           |   loopback web server (token) -----+--> web UI
+----------------------+                        +------------------------------------+     (browser,
                                                                                         SSH tunnel)
```

- **The core API is the seam.** Every interface uses only commands and an event stream that resumes from a sequence number (PRD O17, built in phase 1 step 8). The messages are the `briareu_core::api` types; how they travel (JSON-RPC over the socket or the SSH relay, WebSocket for the browser) is an open question in `OPEN_QUESTIONS.md`.
- **Many clients, one service.** The data directory admits one process (its lock), and that process is the service, so the desktop app, a TUI and a browser can follow the same run at the same time. Closing an interface detaches it; the workers keep running.
- **Host-local things stay on their host:** repository paths, the data directory, worktrees, CLIs and their credentials. A remote orchestration points at a repository on the server, so pickers and paths in an interface are per host.
- **Reconnecting is catching up:** a client resubscribes from the last sequence number it saw and receives everything that happened while it was away.
- **No exposed ports:** the service listens on a Unix socket; the optional web server binds to loopback with a per-start token; remote access goes through SSH only.
- **The interfaces:** the desktop app (React in Tauri, phase 1); the TUI (Rust, same binary as the CLI, the first new client); the web UI (the same React code in a browser, through a WebSocket implementation of the `Transport` interface of `src/lib/bridge.ts`, right after the TUI).

## Data model (target)

The phase 1 schema that is built is in the phase 1 spec, section 3 (`docs/specs/2026-11-07-phase-1-workers-design.md`). The target below adds playbooks, budgets and dependencies:

```rust
struct Orchestration { id: Uuid, repo_path: PathBuf, base_commit: String, goal: String,
                       playbook: String, status: Status, budget_usd: Option<f64>,
                       created_at: DateTime<Utc> }

struct Task { id: Uuid, orchestration_id: Uuid, title: String, brief: String,
              depends_on: Vec<Uuid>, status: Status }

struct Worker { id: Uuid, task_id: Uuid, provider: Provider, model: Option<String>,
                worktree: PathBuf, branch: String, pid: Option<u32>,
                session_id: Option<String>, usage: TokenUsage, cost_usd: f64,
                status: WorkerStatus }
```

## Why this shape

- **Tauri-free core:** the hard parts (processes, streams, git, state) are testable with plain `cargo test`, and a headless CLI comes for free.
- **Raw lines first:** CLI output formats change between versions (Codex has no schema version). Keeping raw lines turns a format change into a re-parse instead of lost history.
- **Leader as a client:** the leader uses the same orchestrator API as the UI, so the phase 2a leader adds no new execution path and stays fully visible.
