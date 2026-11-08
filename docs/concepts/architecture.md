# Architecture

How Orquestra fits together. What exists today is marked **built**; the rest is the target design, refined by each phase's spec.

## Shape

```
+--------------------------------------------------------------+
| Desktop app (one process)                                    |
|                                                              |
|  React UI (src/)  <-- Tauri events / commands -->  Tauri     |
|   graph, board,                                    shell     |
|   timeline, review                               (src-tauri/)|
|                                                      |       |
|                         orquestra-core (crates/)     v       |
|   +------------------------------------------------------+   |
|   | orchestrator: orchestrations, tasks, queue, budgets  |   |
|   | runner: spawns workers, reads stdout/stderr          |   |
|   | adapters: launch spec + line parser per CLI  [built] |   |
|   | event log: raw lines + canonical events (SQLite)     |   |
|   | git: worktrees, diffs, merges                        |   |
|   | mcp: leader tools (plan_tasks, dispatch_worker, ...) |   |
|   +------------------------------------------------------+   |
+-----------|-------------------------------|------------------+
            | spawn, stdin brief            | MCP (leader only)
            v                               v
   worker CLIs in worktrees           leader CLI (Claude Code)
   claude -p ..., codex exec ...
```

The orchestrator is the only place where state changes. The UI (through Tauri commands) and the leader (through MCP tools) are both clients of it, so every action is recorded and shows up in every view.

## Crates

- **`orquestra-core`** (**built**: events, adapter trait, Claude Code adapter). No Tauri dependency, so it builds and tests anywhere, including CI runners without WebKit.
- **`orquestra-cli`** (**built**: `orquestra replay`). Headless entry point. Today it replays recorded streams through an adapter; later it runs orchestrations without the UI, which is also how the core gets end-to-end tests.
- **`src-tauri`** (**built**: empty window). Window setup, Tauri commands that call the core, and a bridge that forwards core events to the UI in batches.

## Event log

The log is the product: every view, total and replay is computed from it.

1. The runner reads each worker's stdout line by line and stores the **raw line** first, with a per-worker sequence number.
2. The worker's adapter parser turns the line into zero or more **canonical events** (`AgentEvent`, see `crates/orquestra-core/src/event.rs`). Each event references the raw line it came from.
3. A line that fails to parse is stored as a parse error with the raw line. It never stops the run. Since raw lines are kept, a run can be re-parsed after the adapter is fixed.
4. The runner adds lifecycle records that adapters cannot see: spawned (pid), stderr output, exit code, cancellation.
5. Events go to the UI in batches (about every 16 ms) to keep up with 8 parallel streams.

Canonical event kinds (**built**): `session_started`, `message`, `tool_call`, `command`, `tool_result`, `file_changed`, `usage`, `permission_denied`, `error`, `completed`. `completed` carries the run's `permission_denials` (tool, summary, input). Three rules matter for consumers:

- **`usage` is a live estimate.** Claude Code repeats and grows the usage of one model call across lines, so consumers keep the latest `usage` per `message_id`. The authoritative totals and cost are in `completed`.
- **`permission_denied` is the live signal, `completed.permission_denials` the record.** Both describe the same denials; count them from one or the other, never both.
- **`file_changed` is a hint.** A shell command can write files without any structured trace (verified: `printf ... > hello.txt` produced no file event). The worktree's git status is the source of truth for what changed.

Planned envelope stored around each event:

```rust
struct LoggedEvent {
    orchestration_id: Uuid,
    worker_id: Uuid,
    seq: u64,          // per worker, monotonic
    raw_line_seq: u64, // the raw line this event came from
    ts: DateTime<Utc>,
    event: AgentEvent,
}
```

## Storage

SQLite through `rusqlite` with the bundled SQLite (decided 2026-11-07), so every platform runs the same SQLite version.

- **One writer.** A dedicated thread owns the only write connection. The runner and orchestrator send it records over a channel; it commits them in batched transactions (about every 16 ms), which keeps up with 8 streams without one transaction per line.
- **Many readers.** Views and replay read through separate connections; WAL mode lets them read while the writer commits.
- **Migrations** with `rusqlite_migration`, embedded in the binary and applied at startup.

## Bridge to the UI

- Every Rust type that crosses the Tauri bridge derives `ts_rs::TS`, and `ts-rs` writes the matching TypeScript into `src/bindings/`. Those files are committed and never edited by hand; CI regenerates them and fails on any difference.
- `u64` fields become `number`: JSON carries them as numbers, while `ts-rs` would otherwise declare `bigint`. Set once for every type with `TS_RS_LARGE_INT = "number"` in `.cargo/config.toml`, next to `TS_RS_EXPORT_DIR = "src/bindings"` (**built**).
- `src/lib/bridge.ts` is the only frontend module that calls `invoke` or `listen`, and it types both with the generated types. Commands are the Tauri commands in `src-tauri/`; events are the batched log records.

## Workers

- One worker = one subtask run = one CLI process in its own git worktree, on a branch created from the orchestration's base commit. The user's branch and working tree are never touched.
- The adapter builds the launch (`LaunchSpec`: program, args, working directory, stdin). The brief goes on stdin.
- Claude Code workers are isolated from the user's global configuration: `--setting-sources project`, `--strict-mcp-config`, `--tools Read,Edit,Write,Glob,Grep,Bash`, an explicit `--permission-mode`, and `--permission-prompts none` (anything that would prompt is denied and listed in the result). Rationale and verification: `agent-cli-contracts.md`.
- Commands beyond edits come from the orchestration's allowlist, passed as `--allowedTools` rules (phase 1). Live approval from the UI through `--permission-prompt-tool` comes with the MCP server (phase 2).
- Cancellation is generic (terminate, then kill after a grace period), so adapters do not implement it.

## Leader (phase 2)

The leader is an agent CLI (Claude Code by default) connected to Orquestra's MCP server. It never spawns processes; it calls tools:

| Tool | Effect |
| --- | --- |
| `plan_tasks` | Registers the plan (subtasks, suggested provider, dependencies) and waits for the user's approval in the UI |
| `dispatch_worker` | Creates the worktree and launches a worker with a brief |
| `get_worker_status` | Status, time, tokens and cost of one or more workers |
| `read_result` | The worker's final result and a summary of its diff (not the transcript) |
| `cancel_worker` | Stops a worker and marks its subtask |

The transport is an open question (`OPEN_QUESTIONS.md`); the leaning is a Streamable HTTP endpoint inside the app on 127.0.0.1 with a per-run token, passed to the leader with `--mcp-config`. The same server can later answer worker permission prompts through `--permission-prompt-tool`.

## Service and clients (phase 2.5)

Decided 2026-11-07: the core runs as a service (`orquestra serve`), locally and on the user's servers, and every interface is a client of it: the desktop app, a terminal UI (TUI), a web UI and the CLI. Phase 1 still runs the core inside the desktop app; phase 2.5 moves it into the service without changing the API.

```
laptop                                          server (VPS), or the laptop itself
+----------------------+                        +------------------------------------+
| desktop app (Tauri)  |--+                     | orquestra serve (core service)     |
+----------------------+  |  Unix socket        |   orchestrator, runner, SQLite,    |
| TUI (terminal)       |--+-- (local) --------->|   worktrees, worker CLIs           |
+----------------------+  |  or SSH relay       |                                    |
| CLI                  |--+  (remote)           |   loopback web server (token) -----+--> web UI
+----------------------+                        +------------------------------------+     (browser,
                                                                                         SSH tunnel)
```

- **The core API is the seam.** Every interface uses only commands and an event stream that resumes from a sequence number (PRD O17, built in phase 1 step 8). The messages are the `orquestra_core::api` types; how they travel (JSON-RPC over the socket or the SSH relay, WebSocket for the browser) is an open question in `OPEN_QUESTIONS.md`.
- **Many clients, one service.** The data directory admits one process (its lock), and that process is the service, so the desktop app, a TUI and a browser can follow the same run at the same time. Closing an interface detaches it; the workers keep running.
- **Host-local things stay on their host:** repository paths, the data directory, worktrees, CLIs and their credentials. A remote orchestration points at a repository on the server, so pickers and paths in an interface are per host.
- **Reconnecting is catching up:** a client resubscribes from the last sequence number it saw and receives everything that happened while it was away.
- **No exposed ports:** the service listens on a Unix socket; the optional web server binds to loopback with a per-start token; remote access goes through SSH only.
- **The interfaces:** the desktop app (React in Tauri, phase 1); the TUI (Rust, same binary as the CLI, the first new client); the web UI (the same React code in a browser, through a WebSocket implementation of the `Transport` interface of `src/lib/bridge.ts`, right after the TUI).

## Data model (target)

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
- **Leader as a client:** the leader uses the same orchestrator API as the UI, so the phase 2 leader adds no new execution path and stays fully visible.
