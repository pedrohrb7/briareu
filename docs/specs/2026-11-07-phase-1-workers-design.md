# Phase 1 - Workers with hand-written subtasks: technical design

> Written when the product was called Orquestra (codename); read it as Briareu.

- **Date:** 2026-11-07
- **Status:** Implemented (2026-11-08); approved 2026-11-07
- **Related plan:** [`docs/plans/2026-11-07-phase-1-workers-plan.md`](../plans/2026-11-07-phase-1-workers-plan.md)

## Summary

Phase 1 turns the scaffold into a working orchestrator: the user writes subtasks by hand, Orquestra runs each one as a Claude Code worker in its own git worktree with a concurrency limit, records everything in a local SQLite event log, and shows it live on a board and in a worker panel.

What changes, by layer:

| Layer | Path | Change |
| --- | --- | --- |
| Core | `crates/orquestra-core/` | New modules `store` (SQLite, single writer), `git` (git CLI), `runner` (one worker process), `orchestrator` (queue, state machine, cancel, recovery) and `api` (transport-agnostic request/response types, dispatch and a catch-up event subscription). Small additive changes to `event.rs`, `adapter/mod.rs` and `adapter/claude_code.rs` (allowlist, permission denials). All bridge types derive `ts_rs::TS`. |
| Test support | `crates/orquestra-fake-agent/` (new) | A fake `claude` binary that replays recorded fixtures, so runner, orchestrator and end-to-end tests are free and deterministic. |
| Headless CLI | `crates/orquestra-cli/` | New `run`, `list`, `show`, `log` subcommands over the core API. |
| Desktop shell | `src-tauri/` | One thin transport: `api_call`, `api_subscribe` (Tauri `Channel`), `api_unsubscribe`, plus the host-local `pick_directory`. Data dir wiring, capabilities, graceful shutdown. |
| Frontend | `src/` | Generated bindings in `src/bindings/`, `src/lib/bridge.ts`, one external store fed only by snapshots plus the subscription stream, and the four screens of the plan. |

## Background

This spec implements exactly the plan's scope: business rules 1-20 plus 9a, its edge cases and its four screens. It follows these decisions:

- **Resolved 2026-11-07 (`OPEN_QUESTIONS.md`):** per-orchestration command allowlist passed as `--allowedTools` rules; `ts-rs` generated types plus a single `src/lib/bridge.ts`; `rusqlite` (bundled) with one writer thread, WAL and `rusqlite_migration`.
- **Constraints (`CONSTRAINTS.md`):** core has no Tauri dependency; workers only through `AgentAdapter`; one worktree and branch per worker; every stdout line stored raw before it is parsed; mandatory Claude Code isolation flags; minimal Tauri capabilities; nothing leaves the machine except what the CLI sends to its provider.
- **Remote mode seam (decided 2026-11-07, coordinator message):** the core will later also run as a daemon (`orquestra serve`) on a server, reached by the desktop app through an SSH tunnel. Phase 1 does not build it, but the core API is transport-agnostic and the UI builds its state only from snapshots plus a catch-up stream, so a remote transport can be added without touching the UI or the core internals. See "Remote readiness".

Existing code it builds on:

- `crates/orquestra-core/src/event.rs`: `AgentEvent` (`kind`-tagged), `TokenUsage`, `RunResult`.
- `crates/orquestra-core/src/adapter/mod.rs`: `AgentAdapter`, `StreamParser`, `LaunchRequest`, `LaunchSpec`, `PermissionMode`, `Provider`.
- `crates/orquestra-core/src/adapter/claude_code.rs`: verified launch flags (`--flag=value` form, brief on stdin), parser tested on five recorded fixtures, `ClaudeCodeAdapter::with_program` for tests.
- `crates/orquestra-cli/src/main.rs`: `orquestra replay`.
- `src-tauri/src/lib.rs`: window startup with the no-display check. `src/`: React 19 shell with the empty state and `src/styles/tokens.css`.

Verified facts this design relies on (2026-11-07, Claude Code 2.1.319): the launch command in `docs/concepts/agent-cli-contracts.md`; `result.is_error` is authoritative; per-call usage on `assistant` lines is an estimate and totals come from `result`; shell writes leave no file event; denials arrive as a `tool_result` with `is_error`, a `tool_result_meta[].permission_decision.decision: "reject"` and an entry in `result.permission_denials` (fixture `permission_denied.jsonl`, which also contains a `system`/`permission_denied` line, now listed in the contracts doc). Repeated `--allowedTools=` arguments with the `Bash(<prefix> *)` form work (fixture `allowlist_two_rules.jsonl`).

## Design

### 1. Shape

```
                       +--------------------- orquestra-core ----------------------+
 src/ (React)          |  api        Orquestra handle, ApiRequest/ApiResponse,     |
  store <- bridge.ts --+--> dispatch(), subscribe(from cursor) -> StreamMessage    |
         (Tauri IPC)   |   |                                   ^                   |
 orquestra-cli --------+-->|                                   | committed batches |
  (in-process)         |   v                                   |                   |
                       |  orchestrator  (tokio)  --- WriteMsg --> store writer     |
                       |   queue, state machine,    (bounded      thread (sqlite,  |
                       |   cancel, recovery          mpsc)        WAL, ~16 ms tx)  |
                       |   |                                      store readers    |
                       |   v                                      (spawn_blocking) |
                       |  runner (tokio, one task per worker)                      |
                       |   spawn via adapter, read stdout/stderr, parse, classify  |
                       |   git (git CLI): worktrees, dirty check, changed files    |
                       +-----------------------------------------------------------+
```

Rules that hold everywhere:

- `api` is the only public entry point for clients (CLI, Tauri, future daemon). `store`, `git`, `runner` and `orchestrator` are `pub(crate)`. `adapter` and `event` stay public (vocabulary, used by `replay`).
- The writer thread is the single place where state changes are persisted and sequenced. Every committed change to a worker or orchestration row appends at least one log entry in the same transaction, so a global cursor fully determines client state.
- Publish after commit: clients only ever see what is already stored (rule 15, and replay fidelity in the PRD).

### 2. Changes to existing core types

**`crates/orquestra-core/src/event.rs`**

- New variant, live signal of a denial (rule 20):

  ```rust
  /// The provider refused a tool call or command that needed approval nobody could give.
  /// The run goes on. The authoritative list is `RunResult::permission_denials`.
  PermissionDenied { call_id: Option<String>, tool: String, summary: String },
  ```

- `RunResult` gains the final list, with `#[serde(default)]` so events stored before this field still deserialize:

  ```rust
  #[serde(default)]
  pub permission_denials: Vec<PermissionDenial>,

  pub struct PermissionDenial {
      pub call_id: Option<String>,
      pub tool: String,
      /// Human-readable target: the command for shell tools, the path for file tools,
      /// otherwise the tool name.
      pub summary: String,
      /// The tool input exactly as the provider reported it.
      pub input: serde_json::Value,
  }
  ```

- Every public type derives `ts_rs::TS` with `#[ts(export)]`. Evolution policy for stored JSON: changes to `AgentEvent` are additive with serde defaults. A breaking change needs a migration that re-parses from `raw_lines`.

**`crates/orquestra-core/src/adapter/mod.rs`**

- `LaunchRequest` gains `pub allowed_commands: Vec<String>`: provider-neutral command prefixes from the orchestration's allowlist (rule 9a). `LaunchRequest::new` sets it empty.
- `validate()` rejects entries that are empty after trimming, contain control characters or `(` / `)` (they would break the rule syntax), or are duplicates: new `LaunchError::InvalidAllowedCommand { command: String, reason: &'static str }`.
- `Provider` and `PermissionMode` derive `TS`.

**`crates/orquestra-core/src/adapter/claude_code.rs`**

- Launch: one `--allowedTools=Bash(<prefix> *)` argument per entry, after `--permission-mode`. Verified 2026-11-07 with two repeated arguments (fixture `allowlist_two_rules.jsonl`): `Bash(node -e *)` allowed `node -e "console.log(7)"`, `Bash(npm test *)` allowed the bare `npm test`, and `perl -e` was denied. `:*` is the equivalent older suffix used in `permission_denied.jsonl`. Values keep the `--flag=value` form.
- Parser: `tools_by_call` stores `(tool, summary)` per call id (summary: `input.command` for `Bash`, `input.file_path` / `input.path` for file tools, else the tool name).
- `user` lines: for each `tool_result_meta[]` entry with `permission_decision.decision == "reject"`, emit `PermissionDenied` after that call's `ToolResult`. The `system`/`permission_denied` line stays ignored, so a denial is counted once (see Alternatives).
- `result` line: map `permission_denials[]` (`tool_name`, `tool_use_id`, `tool_input`) into `RunResult::permission_denials`, with the same summary rule.
- Tests: `permission_denied.jsonl` yields exactly one `PermissionDenied { tool: "Bash", summary: "python3 -c \"print(42)\"" }` and one entry in `permission_denials`; launch with an allowlist; invalid allowlist entries rejected; other fixtures yield no denials.

### 3. Data model and storage

#### 3.1 Data directory (host-local)

The core owns one data directory on the host that runs it.

| Item | Path |
| --- | --- |
| Database | `<data>/orquestra.sqlite3` (+ `-wal`, `-shm`) |
| Single-instance lock | `<data>/orquestra.lock` (`std::fs::File::try_lock`, stable since Rust 1.89) |
| Worktrees | `<data>/worktrees/<orchestration short id>/<task slug>/` |
| Logs | `<data>/logs/` |

`<data>` resolution:

- Desktop: `ORQUESTRA_DATA_DIR` if set (tests, Xvfb checks), else Tauri `app.path().app_local_data_dir()` (`<local data dir>/dev.orquestra.desktop`).
- CLI: `--data-dir`, else `ORQUESTRA_DATA_DIR`, else `dirs::data_local_dir()/dev.orquestra.desktop`, the same folder the desktop uses, so headless runs appear in the app.
- The local (not roaming) data dir is used because worktrees are large and machine-specific; on Linux and macOS it equals the data dir, on Windows it is `LocalAppData` instead of `RoamingAppData`.
- Created with mode `0700` on Unix: the database holds everything workers printed.

The lock means one process owns a data dir at a time; a second desktop or CLI on the same dir fails with `OpenError::AlreadyRunning`. Without it, restart recovery in one process would mark the other's running workers `interrupted`.

#### 3.2 Identifiers and time

- IDs are UUID v4, stored as hyphenated `TEXT`. The orchestration short id is the first 8 hex characters of its id (32 random bits). A collision with a leftover branch is handled by the "branch already exists" edge case.
- Timestamps are Unix milliseconds (`INTEGER`) in UTC, created from `SystemTime`. No date crate in the core; the frontend formats them.

#### 3.3 Migration `0001_initial.sql`

Embedded with `include_str!` and applied by `rusqlite_migration` (`Migrations::from_slice(&[M::up(..)])`, `to_latest`), which keeps the schema version in `PRAGMA user_version`.

```sql
CREATE TABLE orchestrations (
  id               TEXT PRIMARY KEY,
  short_id         TEXT NOT NULL UNIQUE,
  goal             TEXT NOT NULL CHECK (length(trim(goal)) > 0),
  repo_path        TEXT NOT NULL,              -- repository root on the host
  base_commit      TEXT NOT NULL,              -- full SHA of HEAD at start (rule 3)
  base_ref         TEXT,                       -- branch name at start, NULL when detached
  dirty_at_start   INTEGER NOT NULL CHECK (dirty_at_start IN (0, 1)),  -- user confirmed (rule 4)
  provider         TEXT NOT NULL,              -- 'claude_code'
  model            TEXT,                       -- requested model, NULL = CLI default
  concurrency      INTEGER NOT NULL CHECK (concurrency BETWEEN 1 AND 8),
  permission_mode  TEXT NOT NULL CHECK (permission_mode IN ('accept_edits', 'bypass_permissions')),
  allowed_commands TEXT NOT NULL,              -- JSON array of strings (rule 9a), never updated
  created_at       INTEGER NOT NULL,
  finished_at      INTEGER,                    -- set when the last worker reaches a final state
  last_event_id    INTEGER NOT NULL DEFAULT 0  -- id of the last log entry that changed this row
);

CREATE TABLE tasks (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  position         INTEGER NOT NULL,           -- order written by the user (rule 8)
  title            TEXT NOT NULL,
  slug             TEXT NOT NULL,
  brief            TEXT NOT NULL,
  UNIQUE (orchestration_id, position),
  UNIQUE (orchestration_id, title),
  UNIQUE (orchestration_id, slug)
);

CREATE TABLE workers (
  id                  TEXT PRIMARY KEY,
  orchestration_id    TEXT NOT NULL REFERENCES orchestrations (id),
  task_id             TEXT NOT NULL REFERENCES tasks (id),
  provider            TEXT NOT NULL,
  model               TEXT,                    -- from session_started, else the requested one
  state               TEXT NOT NULL CHECK (state IN
                        ('queued', 'starting', 'running', 'succeeded', 'failed', 'cancelled', 'interrupted')),
  failure_reason      TEXT,                    -- WorkerFailureReason, snake_case
  failure_message     TEXT,
  branch              TEXT NOT NULL,           -- orquestra/<short id>/<slug>
  worktree_path       TEXT NOT NULL,
  pid                 INTEGER,
  session_id          TEXT,
  exit_code           INTEGER,
  exit_signal         INTEGER,
  started_at          INTEGER,                 -- process spawned
  ended_at            INTEGER,
  cancel_requested_at INTEGER,
  usage_input         INTEGER NOT NULL DEFAULT 0,
  usage_output        INTEGER NOT NULL DEFAULT 0,
  usage_cache_read    INTEGER NOT NULL DEFAULT 0,
  usage_cache_write   INTEGER NOT NULL DEFAULT 0,
  usage_final         INTEGER NOT NULL DEFAULT 0,  -- 1 once replaced by result totals (rule 13)
  cost_usd            REAL,                        -- NULL = unknown
  cost_final          INTEGER NOT NULL DEFAULT 0,
  last_step           TEXT,                        -- JSON LastStep (rule 12)
  denials             TEXT NOT NULL DEFAULT '[]',  -- JSON PermissionDenial[] (rule 20)
  changed_files       TEXT,                        -- JSON ChangedFile[], NULL until computed (rule 16)
  hints               TEXT NOT NULL DEFAULT '[]',  -- JSON WorkerHint[]
  created_at          INTEGER NOT NULL,
  last_event_id       INTEGER NOT NULL DEFAULT 0,
  UNIQUE (task_id)                                 -- one worker per subtask in phase 1 (rule 6)
);
CREATE INDEX workers_by_orchestration ON workers (orchestration_id);
CREATE INDEX workers_by_last_event    ON workers (last_event_id);
CREATE INDEX workers_active           ON workers (state) WHERE state IN ('queued', 'starting', 'running');
CREATE INDEX orchestrations_by_last_event ON orchestrations (last_event_id);

-- Every stdout line, stored before it is parsed (rule 15).
CREATE TABLE raw_lines (
  worker_id   TEXT NOT NULL REFERENCES workers (id),
  line_seq    INTEGER NOT NULL,                -- 1-based, per worker
  received_at INTEGER NOT NULL,
  bytes       BLOB NOT NULL,                   -- exact bytes without the trailing newline
  truncated   INTEGER NOT NULL DEFAULT 0,      -- 1 only past the 64 MiB guard
  PRIMARY KEY (worker_id, line_seq)
);

-- The log: canonical events and runner lifecycle records in one ordered sequence per worker.
CREATE TABLE events (
  id               INTEGER PRIMARY KEY AUTOINCREMENT,  -- global cursor, commit order, never reused
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),
  seq              INTEGER NOT NULL,                   -- 1-based, per worker
  ts               INTEGER NOT NULL,
  raw_line_seq     INTEGER,                            -- the raw line it came from, if any
  source           TEXT NOT NULL CHECK (source IN ('agent', 'runner')),
  kind             TEXT NOT NULL,                      -- AgentEvent or RunnerRecord kind
  payload          TEXT NOT NULL,                      -- JSON, see 3.4
  UNIQUE (worker_id, seq),
  FOREIGN KEY (worker_id, raw_line_seq) REFERENCES raw_lines (worker_id, line_seq)
);
CREATE INDEX events_by_orchestration ON events (orchestration_id, id);
```

Notes:

- `events` and `raw_lines` are rowid tables, not `WITHOUT ROWID`: payloads and lines can be large (tool output), which the SQLite docs advise against for `WITHOUT ROWID`.
- `AUTOINCREMENT` guarantees ids are never reused, which matters because remote clients will persist cursors.
- Tasks and workers are separate tables although phase 1 is 1:1, because phase 3 reruns create several workers per task. `UNIQUE (task_id)` is dropped then.
- In-order reads: a worker's log is `WHERE worker_id = ? AND seq > ? ORDER BY seq LIMIT ?` (unique index). Catch-up for an orchestration is `WHERE orchestration_id = ? AND id > ? ORDER BY id` (`events_by_orchestration`), and the global stream is `WHERE id > ? ORDER BY id` (primary key).

#### 3.4 How log entries are serialized

- `source = 'agent'`: `payload` is `serde_json::to_string(&AgentEvent)`, exactly the JSON `orquestra replay` prints today, `kind` tag included. `kind` duplicates the tag for filtering.
- `source = 'runner'`: `payload` is the JSON of `RunnerRecord` (new, `#[serde(tag = "kind", rename_all = "snake_case")]`):

| `kind` | Fields | Written when |
| --- | --- | --- |
| `state_changed` | `state`, `reason: Option<WorkerFailureReason \| InterruptReason>`, `message: Option<String>` | Every worker state change, including the initial `queued` |
| `spawned` | `pid`, `program`, `args` | Process started |
| `stderr` | `text` (lossy UTF-8, one line) | Each stderr line |
| `parse_error` | `message` (row has `raw_line_seq`) | A stdout line fails to parse or is not UTF-8 |
| `cancel_requested` | - | User asked to cancel |
| `exited` | `code: Option<i32>`, `signal: Option<i32>` | Process ended |
| `changed_files` | `files: ChangedFile[]` | After the worker ends (rule 16) |
| `changed_files_error` | `message` | Git could not compute them (worktree missing, ...) |
| `orphan_terminated` | `pid` | Restart recovery killed a leftover process group |
| `internal_error` | `message` | A runner task failed unexpectedly |

Reading builds `LogEntry { id, orchestration_id, worker_id, seq, ts, raw_line_seq, body }` where `body` is `EntryBody` (`#[serde(tag = "source")]`): `{ source: "agent", event: AgentEvent }` or `{ source: "runner", record: RunnerRecord }`.

#### 3.5 Connections and pragmas

- Writer: `journal_mode = WAL`, `synchronous = NORMAL` (no corruption on power loss; an app crash loses nothing that was committed), `foreign_keys = ON`.
- Readers: `foreign_keys = ON`, `query_only = ON`, `busy_timeout = 5000`. A small pool (up to 4) of reader connections, used inside `tokio::task::spawn_blocking`. A snapshot that returns a cursor runs inside one read transaction, so the rows and the cursor agree.

#### 3.6 Migration policy and rollback

- Before migrating, the store reads `user_version`. If it is higher than the binary's latest migration, `open` fails with `OpenError::SchemaTooNew { found, supported }` instead of relying on `rusqlite_migration` behavior, which its docs leave unspecified.
- Before applying any migration to a non-empty database (`user_version > 0`), the file is copied to `orquestra.sqlite3.bak-v<old>` using SQLite's online backup (`rusqlite` `backup` feature). Rollback of a bad release = install the previous build and restore that file.
- No down migrations. No backfill in phase 1 (new database). Zero-downtime does not apply to a local single-user app; migrations run at open, before the writer starts.

### 4. Core modules

New files under `crates/orquestra-core/src/`:

| File | Visibility | Contents |
| --- | --- | --- |
| `lib.rs` | - | `pub mod adapter; pub mod event; pub mod api;` and `pub(crate)` modules below |
| `api/mod.rs` | pub | `Orquestra` handle, `CoreConfig`, `OpenError` |
| `api/types.rs` | pub | All request/response and view types (section 5) |
| `api/dispatch.rs` | pub | `ApiRequest`, `ApiResponse`, `ApiError`, `Orquestra::dispatch` |
| `api/subscription.rs` | pub | `SubscribeRequest`, `Subscription`, catch-up then live |
| `store/mod.rs` | crate | `Store::open` (lock, pragmas, migrations, backup, writer thread), `Store::reader()` |
| `store/migrations/0001_initial.sql` | - | Schema above |
| `store/writer.rs` | crate | Writer thread, `WriteMsg`, batching, sequencing, publish |
| `store/read.rs` | crate | Queries returning `api::types` views |
| `git.rs` | crate | `Git` over the git CLI (section 6) |
| `runner.rs` | crate | `run_worker`: spawn, read, parse, cancel, classify |
| `live.rs` | crate | `LiveState`: per-worker live usage (latest per `message_id`), last step, denials, session |
| `pricing.rs` | crate | Live cost estimate table (open question 3) |
| `orchestrator.rs` | crate | Create, dispatch queue, cancel, repo watcher, recovery, shutdown |
| `state.rs` | crate | `WorkerState` transitions and `classify_exit` |
| `slug.rs` | crate | Title to slug, collision suffixes |

New dependencies of `orquestra-core`: `tokio` 1.x (`rt`, `process`, `io-util`, `sync`, `time`, `macros`), `tokio-util` (`CancellationToken`), `rusqlite` 0.41.1 (`bundled`, `backup`), `rusqlite_migration` 2.6.0, `uuid` 1.x (`v4`, `serde`), `ts-rs` 12.0.1 (`serde-json-impl`, `uuid-impl`), `process-wrap` 10.x (`tokio1`, `process-group`, `job-object`, `kill-on-drop`), `nix` 0.31 (`signal`, Unix only, safe API for `killpg`), `dirs` 7.x, `tracing`. All versions pinned exactly in the workspace. Latest stable on crates.io, checked 2026-11-07: process-wrap 10.0.1, nix 0.31.3, dirs 7.0.0, tokio-util 0.7.20, uuid 1.29.1, tracing 0.1.44, signal-hook 0.4.6 (fake agent), tauri-plugin-dialog 2.8.4.

#### 4.1 Threading model

- **Tokio** runs everything async: the orchestrator, one supervisor task per worker plus its stdout and stderr readers, git commands (`tokio::process`), subscriptions. The core does not create a runtime. `Orquestra::open` takes a `tokio::runtime::Handle`: the CLI passes its `#[tokio::main]` runtime, the desktop passes `tauri::async_runtime::handle().inner()`.
- **Writer thread** (`std::thread`, named `orquestra-writer`) owns the only write connection. Producers send `WriteMsg` over a bounded `tokio::sync::mpsc` (capacity 8192). The thread waits with `handle.block_on(rx.recv())`, which is valid from a non-runtime thread.
- **Readers** run on `spawn_blocking`.
- **Broadcast**: after each commit the writer sends one `Arc<CommittedBatch>` on a `tokio::sync::broadcast` channel (capacity 1024 batches, about 16 s at 60 commits per second).

#### 4.2 Batching: one batch reaches SQLite and the UI

```
runner task --WriteMsg--> [bounded mpsc] --> writer: first msg received at t0
                                              collect until t0 + 16 ms, 4000 msgs,
                                              or a msg that carries an ack
                                              BEGIN; insert/update; COMMIT
                                              re-read changed worker/orchestration rows
                                              ack waiters; broadcast Arc<CommittedBatch>
                                                     |
                     subscription task per client <--+--> maps to StreamMessage::Batch
                                                          (Tauri Channel / CLI stdout)
                     frontend store: queue messages, apply once per requestAnimationFrame
```

- The 16 ms window starts at the first message, so an idle system uses no CPU and a lone event waits at most 16 ms.
- Messages with an ack (create orchestration, state transitions that callers wait on) end the window immediately.
- The same commit produces exactly one published batch, so the SQLite transaction rate and the UI message rate are the same (at most about 60 per second).
- Backpressure: the mpsc is bounded, so if the writer falls behind the runner awaits `send`, stops reading stdout, the pipe fills and the CLI blocks. Memory stays bounded.
- Latency budget against the 300 ms floor: queue wait up to 16 ms, commit (WAL, `NORMAL`) a few ms, IPC a few ms, frame up to 16 ms: typically under 60 ms.

`WriteMsg` (crate-private):

| Variant | Effect in one transaction |
| --- | --- |
| `CreateOrchestration { orchestration, tasks, workers, ack }` | Insert rows; one `state_changed(queued)` entry per worker |
| `Transition { worker_id, to, reason, patch, ack: Option }` | Check the transition (4.4), update row, `state_changed` entry |
| `Line { worker_id, received_at, bytes, truncated, outcome, patch }` | Insert raw line (next `line_seq`), then its entries (`Events(Vec<AgentEvent>)` or `ParseError(String)`) with `raw_line_seq` set, then apply the live `patch` |
| `Record { worker_id, record, patch, ack: Option }` | One runner entry plus an optional row patch |
| `Recover { ack }` | Startup recovery (4.7) |

The writer assigns `line_seq`, `seq` and the global `id`, keeping `next_seq` per worker in memory (loaded with `MAX(seq)` on first use). Because sequencing happens in one thread, entries from the orchestrator (cancel requested) and from the runner (lines) can never get out of order or collide. Every row patch sets `last_event_id` to the id of the entry it came with.

`CommittedBatch { cursor, entries: Vec<LogEntry>, workers: Vec<WorkerView>, orchestrations: Vec<OrchestrationSummary> }`, where `workers` and `orchestrations` are the rows changed in that commit, re-read after commit.

#### 4.3 Runner (`runner.rs`)

```rust
pub(crate) async fn run_worker(ctx: WorkerContext, cancel: CancellationToken) -> WorkerOutcome;
```

`WorkerContext` holds the adapter (`Arc<dyn AgentAdapter>`), the `LaunchRequest`, the worker and orchestration ids, the base commit, the `Git` handle, the writer sender and the timing config (`kill_grace` 5 s, `pipe_drain` 2 s, `max_line_bytes` 64 MiB).

Steps:

1. `Transition(starting)` (acked).
2. Repository still present, else `failed(repo_missing)`.
3. Under the per-repository git mutex: refuse if the worktree path exists (`failed(worktree_exists)`, message names the path) or the branch exists (`failed(branch_exists)`); else `git worktree add`. Git failure: `failed(worktree_failed)` with git's stderr. Nothing existing is ever overwritten.
4. `adapter.launch_spec(&request)` then spawn through `process-wrap`: `ProcessGroup::leader()` on Unix, `JobObject` on Windows, `KillOnDrop`; stdin, stdout and stderr piped; cwd = worktree. `ErrorKind::NotFound` gives `failed(cli_not_found)` with hint `install_cli`; other spawn errors give `failed(spawn_failed)`.
5. One `Record(spawned)` plus `Transition(running)` with `pid` and `started_at`.
6. Write the brief to stdin and close it. A broken pipe is ignored (the CLI exited early; stderr and the exit code explain it).
7. `tokio::select!` loop until the process exits:
   - stdout: `read_until(b'\n')` into a buffer capped at `max_line_bytes` (beyond it the rest of the line is discarded, the stored line is flagged `truncated` and a `parse_error` notes it). Strip `\n` / `\r\n`. Invalid UTF-8 gives `ParseError("line is not valid UTF-8")`. Else `parser.parse_line`. `LiveState` updates the patch: usage (sum of the latest usage per `message_id`), cost estimate (`pricing.rs`, `None` when the model is unknown), `last_step`, `model` and `session_id` from `SessionStarted`, `denials` from `PermissionDenied`. One `WriteMsg::Line` carries the raw line, its outcome and the patch, so they commit together and the raw line comes first.
   - stderr: one `Record(stderr)` per line (lossy UTF-8, same cap).
   - `cancel` fired: `Record(cancel_requested)`; on Unix `SIGTERM` to the process group; wait up to `kill_grace`; then `start_kill()` (SIGKILL to the group, or terminate the job on Windows).
8. After exit: wait up to `pipe_drain` for both pipes to reach EOF, then kill the process group anyway (a background process the agent started may still hold the pipes), and `Record(exited)`.
9. `git.changed_files(worktree, base)`: `Record(changed_files)` (also stored on the row) or `Record(changed_files_error)`.
10. `classify_exit` (4.4) then `Transition(final)` with the final patch: when a `Completed` was seen, its `usage`, `cost_usd`, `session_id` and `permission_denials` replace the live values and `usage_final` / `cost_final` become 1 (rule 13). Without a result, the estimates stay and are still labeled as estimates.

Parsing happens in the runner task, not in the writer, so a slow parser cannot stall commits for other workers. A panic in a worker task is caught by the orchestrator through its `JoinHandle`: `Record(internal_error)` and `failed(internal)`.

#### 4.4 Worker state machine (`state.rs`)

Rule 10 states and the only allowed transitions:

| From | To |
| --- | --- |
| (new) | `queued` |
| `queued` | `starting`, `cancelled`, `failed` (repo missing at dispatch), `interrupted` |
| `starting` | `running`, `failed`, `cancelled`, `interrupted` |
| `running` | `succeeded`, `failed`, `cancelled`, `interrupted` |
| `succeeded`, `failed`, `cancelled`, `interrupted` | none (final in phase 1) |

The writer rejects any other transition (logged as an error, ack returns `Err`), as a second line of defense behind the orchestrator.

`classify_exit(cancel_requested_before_exit, exit, result, repo_missing) -> (WorkerState, Option<WorkerFailureReason>)` (rule 11 and edge cases), first match wins:

| Condition | State | Reason |
| --- | --- | --- |
| Cancel requested before the process exited | `cancelled` | - |
| Repository watcher stopped it | `failed` | `repo_missing` |
| Killed by a signal not sent by Orquestra | `failed` | `killed_by_signal` |
| Exit code not 0 | `failed` | `exit_nonzero` |
| No `Completed` event | `failed` | `no_result` |
| `Completed.is_error` | `failed` | `result_error` (message = result text, for example the provider's budget message) |
| Otherwise (code 0, result not an error) | `succeeded` | - |

`WorkerFailureReason`: `cli_not_found`, `spawn_failed`, `worktree_exists`, `branch_exists`, `worktree_failed`, `repo_missing`, `killed_by_signal`, `exit_nonzero`, `no_result`, `result_error`, `internal`.

`WorkerHint` (shown by the panel): `install_cli` (reason `cli_not_found`); `log_in` (failed before any `SessionStarted` with reason `exit_nonzero`, `no_result` or `result_error`: "run `claude` once to log in"; refined once a not-logged-in fixture is recorded, open question 4); `may_still_be_running { pid }` (recovery could not verify an orphan, 4.7).

#### 4.5 Orchestrator (`orchestrator.rs`) and the concurrency queue

- `create(input: NewOrchestration) -> OrchestrationDetail`: validate (5.4), resolve the repository (`git.repo_root`), read `HEAD` (rule 3), check dirty (`git.dirty_paths`); if dirty and `confirm_dirty` is false, fail with `dirty_tree_unconfirmed` and the dirty paths (rule 4, checked again here so a change after the preflight is caught). Compute short id, slugs, branches and worktree paths, send `CreateOrchestration` (acked), then start the dispatcher. Creation and start are one step: a phase 1 draft lives only in the form (open question 10).
- **Dispatcher**, one tokio task per orchestration, holding a `Semaphore` with `concurrency` permits. It walks the queued workers in `position` order: `acquire_owned().await`, then skips the worker if its token is cancelled, else spawns `run_worker` with the permit moved in (released when it ends). Acquiring in one loop keeps the start order equal to the written order (rule 8); spawning all workers at once and letting them race for permits would not.
- `cancel(worker_id)`: queued worker: `Transition(cancelled)` right away and the dispatcher skips it, so it never spawns (rule 17). Starting or running: fire the worker's `CancellationToken`; the runner does the rest. Final workers: `ApiError::Conflict`.
- **Repository watcher**: while an orchestration has active workers, every 5 s check that `repo_path` and its git dir exist. When missing: running and starting workers are stopped like a cancel but end as `failed(repo_missing)`; queued workers fail with the same reason when dispatched. `OrchestrationSummary.repo_missing` is computed on read.
- `shutdown()`: called by the desktop on exit and by the CLI after Ctrl-C. Cancels all active workers with the normal grace (the total is bounded by `kill_grace`, since they stop in parallel), records them as `interrupted` with reason `app_closed`, flushes and joins the writer. Closing the window while workers run asks for confirmation first (decided, open question 9; see section 8).
- Registry: `HashMap<WorkerId, CancellationToken>` and dispatcher handles behind a `Mutex`, plus `HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>` for per-repository git mutations (parallel `git worktree add` in one repository contend on ref and config locks).

#### 4.6 Live cost estimates (`pricing.rs`)

Claude Code reports no per-call cost, so the live cost is `usage x price(model)` from a built-in table keyed by model id, used only while the worker runs and always labeled as an estimate. An unknown model gives `cost_usd = NULL` (shown as "-"). The result's `total_cost_usd` replaces it. The table contents and how they are kept current are open question 3; Codex (phase 2) needs the same table.

#### 4.7 Restart recovery (rule 19)

At `Orquestra::open`, after migrations and before accepting requests, `WriteMsg::Recover` in one transaction:

1. Every worker in `queued`, `starting` or `running` becomes `interrupted` (`state_changed` with reason `app_closed`). Queued workers are included, so nothing starts spending on its own after a restart (open question 8). Their orchestrations get `finished_at`.
2. Orphans: a crash does not kill child process groups on Unix. For each recovered worker with a `pid`: on Linux, if `/proc/<pid>/cwd` resolves to the worker's worktree, `SIGTERM` the group, `SIGKILL` after the grace, and record `orphan_terminated`. When the process exists but cannot be verified (macOS, Windows, other cwd), only add the hint `may_still_be_running { pid }`. On Windows the job object (`KillOnDrop`) should end the tree when the app dies; verified in task 6 (open question 5).
3. Everything recorded before stays untouched and is shown as it was.

### 5. Core API (transport-agnostic)

`orquestra_core::api` is the whole contract between the core and any client. Every type is `serde` serializable and exported with `ts-rs`. The Tauri shell and the CLI are transports over it; neither reaches core internals.

#### 5.1 Handle

```rust
pub struct CoreConfig {
    pub data_dir: PathBuf,
    pub claude_program: String,      // "claude"; tests pass the fake agent
    pub kill_grace: Duration,        // 5 s (rule 17); tests shorten it
    pub batch_window: Duration,      // 16 ms
    pub broadcast_capacity: usize,   // 1024 batches; tests shrink it to force lag
}

impl Orquestra {
    pub async fn open(config: CoreConfig, runtime: tokio::runtime::Handle) -> Result<Orquestra, OpenError>;
    pub async fn dispatch(&self, request: ApiRequest) -> Result<ApiResponse, ApiError>;
    pub async fn subscribe(&self, request: SubscribeRequest) -> Result<Subscription, ApiError>;
    pub async fn shutdown(self);
    // Typed convenience methods with the same semantics, used in-process by the CLI and tests:
    pub async fn create_orchestration(&self, input: NewOrchestration) -> Result<OrchestrationDetail, ApiError>;
    // ... one per ApiRequest variant
}

impl Subscription { pub async fn next(&mut self) -> Option<StreamMessage>; }
```

`OpenError`: `AlreadyRunning { lock_path }`, `SchemaTooNew { found, supported }`, `Io`, `Sqlite`, `Migration`.

#### 5.2 Requests and responses

`ApiRequest` is `#[serde(tag = "method", content = "params", rename_all = "snake_case")]`; `ApiResponse` uses the same variant names with `content = "result"`. The TypeScript bridge derives the response type of each method from these two generated unions, with no hand-written mirror.

| Method | Params | Result | Errors |
| --- | --- | --- | --- |
| `app_info` | - | `AppInfo { version, host: HostInfo { os, hostname, data_dir, worktrees_dir }, limits: Limits, tools: ToolStatus { git_version, claude_found } }` | - |
| `preflight_repository` | `{ path }` | `RepoPreflight { repo_root, head_commit, head_ref, dirty_count, dirty_paths (first 50) }` | `repo_not_found`, `repo_not_git`, `repo_bare`, `repo_no_commits` |
| `create_orchestration` | `NewOrchestration` | `OrchestrationDetail` | `invalid_input` (field errors), the four repo errors, `dirty_tree_unconfirmed { dirty_paths }` |
| `list_orchestrations` | - | `OrchestrationList { cursor, items: OrchestrationSummary[] }` (newest first) | - |
| `get_orchestration` | `{ id }` | `OrchestrationDetail { cursor, summary, tasks: TaskView[], workers: WorkerView[] }` | `not_found` |
| `get_worker_log` | `{ worker_id, after_seq, limit (<= 1000) }` | `LogPage { entries: LogEntryView[], last_seq, more }` | `not_found` |
| `get_log_entry` | `{ worker_id, seq }` | `LogEntryView` (never truncated) | `not_found` |
| `get_raw_lines` | `{ worker_id, after_line_seq, limit (<= 1000) }` | `RawLinePage { lines: RawLineView[], more }` | `not_found` |
| `get_raw_line` | `{ worker_id, line_seq }` | `RawLineView` (never truncated) | `not_found` |
| `cancel_worker` | `{ worker_id }` | `WorkerView` | `not_found`, `conflict` (already final) |

Auth: in-process callers only in phase 1; the Tauri capability allows the main window (section 8). The remote transport authenticates through SSH (section 12).

Main view types:

| Type | Fields |
| --- | --- |
| `NewOrchestration` | `goal`, `repo_path`, `tasks: { title, brief }[]`, `concurrency` (default 4), `model: Option`, `allowed_commands: string[]`, `bypass_permissions: bool`, `confirm_dirty: bool` |
| `OrchestrationSummary` | `id`, `short_id`, `goal`, `repo_path`, `repo_missing`, `base_commit`, `base_ref`, `state: running \| finished`, `permission_mode`, `allowed_commands`, `concurrency`, `model`, `created_at`, `finished_at`, `worker_counts` (per state), `totals: Totals`, `last_event_id` |
| `Totals` | `usage: TokenUsage`, `cost_usd: Option<f64>`, `is_estimate` (some worker not final), `cost_partial` (some worker cost unknown). Sum of the workers (rule 13). |
| `TaskView` | `id`, `position`, `title`, `slug`, `brief` |
| `WorkerView` | `id`, `orchestration_id`, `task_id`, `position`, `title`, `provider`, `model`, `state`, `failure: Option<{ reason, message }>`, `hints`, `branch`, `worktree_path`, `pid`, `session_id`, `started_at`, `ended_at`, `usage`, `usage_final`, `cost_usd`, `cost_final`, `last_step: Option<LastStep>`, `denials: PermissionDenial[]`, `changed_files: Option<ChangedFile[]>`, `exit: Option<{ code, signal }>`, `bypass_permissions`, `last_event_id` |
| `LastStep` | `message { text }` \| `command { command }` \| `tool_call { tool, target }`, text cut to 200 characters |
| `ChangedFile` | `path`, `status: added \| modified \| deleted \| type_changed` |
| `LogEntryView` | `LogEntry` fields plus `truncated: bool`. In pages and streams, string fields longer than 16 KiB (tool output, messages, stderr) are cut and flagged; `get_log_entry` returns the full entry (edge case "very long lines"). |
| `RawLineView` | `worker_id`, `line_seq`, `received_at`, `byte_len`, `text` (lossy UTF-8, cut to 16 KiB in pages), `valid_utf8`, `truncated` |
| `Limits` | `concurrency { min: 1, max: 8, default: 4 }`, `title_max: 120`, `brief_max: 100000`, `goal_max: 4000`, `tasks_max: 50`, `allowed_commands_max: 50`, `allowed_command_max: 200` |

`u64` fields map to TypeScript `number` through `TS_RS_LARGE_INT=number` (section 9.1); every value stays far below 2^53.

#### 5.3 Subscription with catch-up

```rust
pub struct SubscribeRequest { pub from: u64, pub entries: EntryScope }
pub enum EntryScope { None, Orchestration { id: Uuid }, Worker { id: Uuid }, All }
pub enum StreamMessage {
    Batch(LogBatch),                 // { cursor, entries, workers, orchestrations }
    CaughtUp { cursor: u64 },        // end of the catch-up phase
}
```

- `from` is the global cursor (`events.id`). It serves both the global and the per-orchestration case: the per-orchestration sequence is the same ids filtered by `orchestration_id`, which keeps one cursor type for every client.
- Summary changes (workers and orchestrations) are always sent; log entries only for the requested scope. Changing focus means subscribing again from the last cursor seen and dropping the old subscription.
- Algorithm, without gaps or duplicates: (1) subscribe to the broadcast first and buffer; (2) in a read transaction, read entries in scope with `id > from` and the workers and orchestrations with `last_event_id > from`, up to the current max id `M`; send them as `Batch` messages of at most 1000 entries; (3) send `CaughtUp { cursor: M }`; (4) forward live batches, dropping entries with `id <= M`.
- Lag: if the broadcast reports `Lagged`, the subscription task catches up again from the last cursor it sent. The client never sees a gap and has no resync logic.
- Snapshots (`list_orchestrations`, `get_orchestration`) return the cursor they were read at, so a client loads a snapshot and subscribes from its cursor.

#### 5.4 Validation (rules 1, 2, 5, 8, 9a)

| Field | Rule | Error |
| --- | --- | --- |
| `goal` | non-empty after trim, at most `goal_max` | `invalid_input` field `goal` |
| `repo_path` | non-empty; git repo with at least one commit and a working tree | field `repo_path`, or the repo error codes |
| `tasks` | 1 to `tasks_max` | field `tasks` |
| `tasks[i].title` | non-empty after trim, at most `title_max`, unique after trim (exact match) | field `tasks[i].title` |
| `tasks[i].brief` | non-empty after trim, at most `brief_max` | field `tasks[i].brief` |
| `concurrency` | 1..8 | field `concurrency` |
| `model` | when set, non-empty after trim | field `model` |
| `allowed_commands` | at most 50 entries, each `LaunchRequest` rules (2) and at most 200 characters | field `allowed_commands[i]` |

`ApiError { code, message, fields: FieldError[] }`, where `FieldError { field, message }`, so the form shows errors next to inputs. The frontend mirrors these checks for instant feedback; the core is authoritative.

### 6. Git

#### 6.1 Choice: git CLI

| Criterion | `git` CLI (chosen) | `git2` (libgit2) | `gix` (gitoxide) |
| --- | --- | --- | --- |
| Correctness vs the user's git | Same binary the user and the agent use: same repository format, extensions, config includes, `safe.directory`, LFS and other filters, hooks | Reimplementation that trails git on newer repository formats and extensions; external filter processes (LFS smudge) are not run the same way | Pure Rust, younger API for mutating operations such as worktree creation |
| Build | Nothing to build | C library (vendored) in every build and CI job | Large dependency tree |
| Worktree add, status, diff vs commit | One command each, stable porcelain with `-z` | Available, but untracked plus tracked vs a commit needs hand-assembly | Partly available |
| Cost | A process per call (milliseconds; a handful of calls per worker) | In-process | In-process |
| Parsing | Porcelain `-z` output is stable by contract | Typed | Typed |

The CLI wins on correctness and maintainability: worktrees must behave exactly as if the user had created them, and git is already a prerequisite of the workflows Orquestra runs. The cost (process spawns, parsing) is negligible at this call rate.

#### 6.2 `git.rs` API

```rust
pub(crate) struct Git { program: PathBuf }
impl Git {
    async fn version(&self) -> Result<String, GitError>;
    async fn repo_root(&self, path: &Path) -> Result<PathBuf, GitError>;        // NotFound, NotARepository, Bare
    async fn head_commit(&self, root: &Path) -> Result<Option<String>, GitError>; // None = no commits
    async fn head_ref(&self, root: &Path) -> Result<Option<String>, GitError>;    // None = detached
    async fn dirty_paths(&self, root: &Path, limit: usize) -> Result<(usize, Vec<String>), GitError>;
    async fn branch_exists(&self, root: &Path, branch: &str) -> Result<bool, GitError>;
    async fn add_worktree(&self, root: &Path, path: &Path, branch: &str, base: &str) -> Result<(), GitError>;
    async fn changed_files(&self, worktree: &Path, base: &str) -> Result<Vec<ChangedFile>, GitError>;
}
```

| Operation | Command |
| --- | --- |
| Repository root | `git -C <path> rev-parse --is-bare-repository --show-toplevel` (bare: refused, no working tree) |
| Base commit (rule 3) | `git -C <root> rev-parse --verify --quiet HEAD^{commit}` (exit 1 = no commits, rule 2) |
| Base ref | `git -C <root> symbolic-ref --quiet --short HEAD` |
| Dirty (rule 4) | `git -C <root> status --porcelain=v1 -z --untracked-files=normal` (renames carry a second path field). Untracked files count as dirty (open question 7). |
| Branch exists | `git -C <root> show-ref --verify --quiet refs/heads/<branch>` |
| Worktree (rules 6, 7) | `git -C <root> worktree add -b <branch> <path> <base_commit>` |
| Changed files (rule 16) | `git -C <wt> diff --name-status -z --no-renames --no-ext-diff <base> --` (tracked files: commits on the branch, staged and unstaged changes) plus `git -C <wt> ls-files --others --exclude-standard -z` (untracked, reported as `added`) |

Every call: arguments as an array (no shell), `-c color.ui=false`, environment `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C`, plus `GIT_OPTIONAL_LOCKS=0` for read-only calls so Orquestra never contends with a worker's own git use. `GitError` keeps the command and git's stderr for the message shown to the user.

Naming:

- **Slug** (`slug.rs`): lowercase ASCII letters and digits kept, every other run of characters becomes one `-`, trimmed, cut to 48 characters; empty gives `task`. Collisions within an orchestration get `-2`, `-3`, ... in written order (edge case "same slug"). Slugs only contain `[a-z0-9-]`, so branch names are always valid refs.
- **Branch**: `orquestra/<short id>/<slug>` (rule 6). **Worktree**: `<data>/worktrees/<short id>/<slug>` (rule 7), outside the repository by construction.
- Worktrees and branches are never removed in phase 1 (rule 18). `git worktree add` registers metadata under the repository's git dir and creates the branch; it never touches the user's checked-out branch, index or working tree (rule 6).

Known limitations, documented in the panel help and the README: submodules are not initialized in worktrees (open question 13); the repository's `post-checkout` hook runs during `git worktree add` as it would for the user (open question 6). Minimum git version: open question 12 (`app_info` reports the version).

### 7. Headless CLI (`crates/orquestra-cli`)

| Command | Behavior |
| --- | --- |
| `orquestra replay --provider claude-code <file>` | Unchanged |
| `orquestra run <orchestration.json> [--yes] [--json] [--data-dir D] [--claude-program P]` | Reads a `NewOrchestration` as JSON (the API type, so the CLI exercises the same contract), creates it (`--yes` sets `confirm_dirty`), subscribes from the returned cursor, prints progress until every worker is final. Human output: one line per state change and last step. `--json`: one `StreamMessage` JSON per line. Ctrl-C: `shutdown()` (workers end `interrupted`), exit 130. Exit 0 when every worker succeeded, 1 when any did not, 2 for invalid input or repository errors. |
| `orquestra list [--json]` | `list_orchestrations` |
| `orquestra show <orchestration id> [--json]` | `get_orchestration` with workers, totals, branches, worktree paths, changed files, denials |
| `orquestra log <worker id> [--raw] [--json]` | Pages through `get_worker_log` or `get_raw_lines` (full entries) |

New dependencies: `tokio` (`rt-multi-thread`, `macros`, `signal`), `uuid`. The CLI never touches `store`, `runner` or `git` directly.

### 8. Tauri layer (`src-tauri/`)

| File | Change |
| --- | --- |
| `Cargo.toml` | Add `orquestra-core`, `tauri-plugin-dialog` 2.8.4, `serde`, `tracing`, `tracing-subscriber`, `tracing-appender` |
| `build.rs` | `tauri_build::try_build(Attributes::new().app_manifest(AppManifest::new().commands(&["api_call", "api_subscribe", "api_unsubscribe", "pick_directory"])))`, so each command gets an `allow-` permission and is no longer allowed by default |
| `capabilities/default.json` | `"permissions": ["core:default", "allow-api-call", "allow-api-subscribe", "allow-api-unsubscribe", "allow-pick-directory"]` (identifier format verified in task 11, open question 15) |
| `src/lib.rs` | `setup`: resolve the data dir (3.1), `Orquestra::open(config, tauri::async_runtime::handle().inner().clone())`, `app.manage(Desktop { core, subscriptions })`; an open error is shown in a native dialog and exits. `WindowEvent::CloseRequested`: when workers are active, `prevent_close()` and ask with a native `tauri-plugin-dialog` confirmation naming how many are running; on confirm (or when none run) close. `RunEvent::Exit`: `block_on(core.shutdown())`. Logging to `<data>/logs/` with daily rotation. |
| `src/commands.rs` | The four commands below |
| `src/subscriptions.rs` | One subscription per window label: a new `api_subscribe` replaces the previous one (page reloads, focus changes); the forwarding task ends when `Channel::send` fails or on unsubscribe |

| Command | Signature | Notes |
| --- | --- | --- |
| `api_call` | `async (state, request: ApiRequest) -> Result<ApiResponse, ApiError>` | One line: `state.core.dispatch(request).await` |
| `api_subscribe` | `async (window, state, request: SubscribeRequest, on_message: Channel<StreamMessage>) -> Result<SubscriptionId, ApiError>` | Spawns a task forwarding `Subscription::next()` into the channel |
| `api_unsubscribe` | `(state, id: SubscriptionId)` | Idempotent |
| `pick_directory` | `async (app) -> Option<String>` | Host-local: native folder dialog through `tauri-plugin-dialog` from Rust, so the frontend needs no `dialog:` permission |

Why a Tauri `Channel` and not Tauri events: the Tauri docs describe the event system as not designed for low latency or high throughput and warn that listeners may process rapid events out of order, while channels "are designed to be fast and deliver ordered data". Ordered delivery is required by the cursor protocol.

The core never depends on Tauri: the shell only converts between Tauri IPC and `api` types. `SubscriptionId` is defined in the core so it is exported with the other types.

### 9. Frontend (`src/`)

#### 9.1 Generated types

- `.cargo/config.toml` (new): `[env] TS_RS_EXPORT_DIR = { value = "src/bindings", relative = true }` and `TS_RS_LARGE_INT = "number"`. The global setting cannot be forgotten on a new field, unlike `#[ts(type = "number")]` per field. Verified 2026-11-07 with ts-rs 12.0.1: with the variable set, `u64` fields are exported as `number`.
- `src/bindings/*.ts`: generated by `cargo test -p orquestra-core export_bindings`, committed, never edited by hand (root `CLAUDE.md` already lists future bindings as generated). Excluded from ESLint.
- All exported types live in `orquestra-core`, so the export runs in the core CI job without WebKit.

#### 9.2 `src/lib/bridge.ts` (the only module importing `@tauri-apps/api`)

```ts
export type Method = ApiRequest["method"];
export type ResultOf<M extends Method> = Extract<ApiResponse, { method: M }>["result"];

export interface Transport {
  call<M extends Method>(request: Extract<ApiRequest, { method: M }>): Promise<ResultOf<M>>;
  subscribe(request: SubscribeRequest, onMessage: (message: StreamMessage) => void): Promise<() => Promise<void>>;
  pickDirectory(): Promise<string | null>;
}
export const tauriTransport: Transport; // invoke("api_call"), new Channel<StreamMessage>(), invoke("api_subscribe")
export class ApiCallError extends Error { readonly error: ApiError }
```

An ESLint `no-restricted-imports` rule forbids `@tauri-apps/*` everywhere except `src/lib/bridge.ts`. Tests use `src/test/fakeTransport.ts`, which implements `Transport` from scripted responses and batches.

#### 9.3 State management

One external store, hand-written (`src/lib/appStore.ts`, about 150 lines), read with React's built-in `useSyncExternalStore` through `src/hooks/useAppStore.ts` with selectors.

- **Justification:** the state has one writer (the stream plus snapshot loads) and many readers, which is exactly what `useSyncExternalStore` serves, with no dependency. Zustand would add a package for a few lines of glue; Redux Toolkit brings concepts this app does not need; React context re-renders every consumer on each batch. The reducer stays a pure function, tested without React.
- **Shape:** `cursor`, `connection` (`connecting | catching_up | live | error`), `orchestrations: Map<id, OrchestrationSummary>`, `details: Map<id, { tasks, workerIds }>`, `workers: Map<id, WorkerView>`, `logs: Map<workerId, { entries, lastSeq, complete, loading }>`, `view` (`home | new | orchestration { id, workerId? }`). No router: a desktop window with four screens does not need URLs.
- **Flow:** startup: `list_orchestrations`, then `subscribe({ from: cursor, entries: none })`. Opening an orchestration: `get_orchestration`, then subscribe again from the store cursor with `entries: orchestration`. Opening a worker panel: page `get_worker_log` from `after_seq = 0`; live entries then append.
- **Applying a batch** (`applyBatch(state, batch)`): rows replace stored ones only when their `last_event_id` is newer (snapshots and stream can arrive in any order); entries with `id <= cursor` or `seq <= lastSeq` are dropped; a `seq` gap triggers a `get_worker_log` from `lastSeq`. Messages are queued and applied once per `requestAnimationFrame`, so React renders at most once per frame. Ticking elapsed times use `useNow(1000)` only on mounted cards of active workers.
- The UI's state comes only from snapshots plus the stream, never from in-process shortcuts, so a remote transport changes nothing above `bridge.ts`.
- New-orchestration form state is local (`useReducer` in the page), not global.

#### 9.4 Screens and components

| Screen / component | File(s) | States and behavior |
| --- | --- | --- |
| App shell | `App.tsx` (providers), `pages/AppShell.tsx` | Sidebar plus main area; a connection banner while `connecting`/`error` with retry |
| Orchestrations list | `components/orchestrations/OrchestrationList.tsx` | Goal, state, total cost (estimate label while running), repository-missing badge; empty state = today's `HomePage`; loading skeleton; error with retry |
| New orchestration | `pages/NewOrchestrationPage.tsx`, `components/new-orchestration/{SubtaskEditor,AllowlistEditor,RepositoryField,DirtyTreeDialog}.tsx` | Goal; repository (Browse button via `pickDirectory`, plus a text field, debounced `preflight_repository` showing root, `HEAD` and dirty count, or the refusal reason); subtasks add, edit, reorder (buttons and keyboard), remove; concurrency 1-8 (default 4); model (optional text); allowlist entries; bypass opt-in with a warning. Start enabled only when rules 1, 2 and 5 hold. Dirty tree: confirmation dialog listing the paths, then `create_orchestration` with `confirm_dirty`. Server field errors shown next to inputs. Submitting state; error toast for other failures. |
| Orchestration view | `pages/OrchestrationPage.tsx`, `components/board/{OrchestrationHeader,Board,WorkerCard}.tsx` | Header: goal, base commit (short SHA plus base ref), state, totals with estimate label, allowlist (read-only, rule 9a), bypass warning, repository-missing notice. Board columns: Queued, Running (`starting` + `running`), Succeeded, Failed, Stopped (`cancelled` + `interrupted`) (open question 11). Card (rule 12): title, state, provider, model, elapsed, input/output tokens, cost (with "est." until final, rule 13), last step, denial count, bypass warning (rule 9). Loading and not-found states. |
| Worker panel | `components/worker/{WorkerPanel,EventStream,EventRow,RawLines,ChangedFiles,DenialsList,FullEntryDialog}.tsx` | Side panel with tabs: Events (default), Raw, Changed files; worktree path and branch with a copy button (rule 18); denied commands (rule 20); hints (install, log in, may still be running); Cancel button while `queued`, `starting` or `running` (rule 17). Events: messages, commands with output, tool calls with results, file-change hints, stderr, parse warnings (rule 14); truncated entries show "Show full" (`get_log_entry`). Raw: original lines, lossy text with byte length, "Show full" (`get_raw_line`). Changed files: list with status after the worker ends, "available when the worker ends" before. Empty, loading and error states per tab. |
| Primitives | `ui/{Button,Badge,Tabs,Dialog,TextField,Spinner}.tsx` | Created only as the first screen needs them |
| Formatting | `lib/format.ts` | Tokens (compact), USD (4 decimals under $1), elapsed, short SHA, last step |
| Form checks | `lib/validation.ts` | Mirror of 5.4 for instant feedback |

**Virtualization:** `@tanstack/react-virtual` 3.14.26 (`--save-exact`) for the event stream and raw lines: headless (styling stays in CSS modules and tokens), dynamic row heights through `measureElement`, small. The list follows the tail while the user is at the bottom and stops following when they scroll up, with a "Jump to latest" button. Overscan 10 rows.

**Tokens:** every new color, size and spacing (state colors for the seven states, card and panel sizes, monospace sizes for logs) goes in `src/styles/tokens.css` and `DESIGN_SYSTEM.md`, never inline. `DESIGN_SYSTEM.md` is still an empty template; filling it with the `design-system` skill before task 13 is open question 14.

**Accessibility:** cards are buttons with an accessible name (title and state); the panel is a labeled region; tabs follow the ARIA tabs pattern; state is never shown by color alone (text label plus color).

### 10. Security and privacy

- Workers launch only through the adapter with the mandatory isolation flags; the existing test asserting them stays. `bypassPermissions` only when `bypass_permissions` is set on the orchestration, recorded in `permission_mode`, and shown on the orchestration and every card (rule 9).
- The allowlist only adds `Bash(<prefix> *)` allow rules; entries cannot contain parentheses or control characters, so one entry cannot inject another rule. Commands outside it that need approval are denied, never prompted (rule 20, `--permission-prompts=none`).
- No shell anywhere: process and git arguments are arrays; values use `--flag=value`.
- Worktrees only under `<data>/worktrees`; Orquestra never writes to the user's working tree.
- The database stores everything workers printed, which can include secrets read from files: data dir `0700` on Unix, nothing sent anywhere, no telemetry. No credentials stored.
- Tauri: four app commands, each with an explicit permission; CSP unchanged; folder picking happens in Rust.

### 11. Observability

- `tracing` with spans carrying `orchestration_id` and `worker_id`. CLI: stderr (`RUST_LOG`-style filter via `ORQUESTRA_LOG`). Desktop: `<data>/logs/orquestra.log`, daily rotation, 7 files kept.
- Logged at `warn`: a commit slower than 100 ms, a batch whose oldest message waited more than 250 ms before commit (the 300 ms floor at risk), subscription lag and re-catch-up, rejected state transitions, orphan handling at recovery.
- Counters kept in memory (batches, entries, max commit time, max queue wait, lag events) are logged on shutdown and at `debug` every 60 s. No metrics backend or alerts: a local app has nobody to page.

### 12. Remote readiness

Decided 2026-11-07, built in its own phase after phase 2:

- **Daemon:** `orquestra serve` (in `orquestra-cli`) runs the same `Orquestra` handle on a server (for example a VPS with Claude Code installed) and owns that host's SQLite, worktrees and worker processes. Workers keep running when the laptop disconnects.
- **Transport:** the desktop app connects through an SSH tunnel using the user's SSH keys and config. The daemon listens only on a Unix socket (or `127.0.0.1`), never on a public port; SSH provides authentication and encryption.
- **Catch-up:** on reconnect, the UI subscribes from its last cursor and receives everything after it, then live batches (5.3), which is the same path it uses locally today.

What phase 1 does to keep that seam:

| Seam | Phase 1 |
| --- | --- |
| One API | `ApiRequest` / `ApiResponse` / `SubscribeRequest` / `StreamMessage` are serde types: the wire messages of any future protocol, unchanged |
| Thin transports | Tauri commands are a one-line pass-through; the CLI uses the same API |
| Client state | Built only from cursor-stamped snapshots plus the catch-up stream |
| Cursors | Global, monotonic, never reused (`AUTOINCREMENT`), safe to persist on a client |
| Host-local values | Repository paths, `data_dir`, `worktrees_dir`, worktree paths and `repo_missing` are host values, labeled as such in `AppInfo.host` |

Where the UI assumes the local filesystem today, and how that changes for a remote host:

- **Repository picker:** `pick_directory` opens a native dialog on the desktop's own filesystem. Remote: replaced by a host-side `list_directories { path }` API method (or a typed path validated with `preflight_repository` on the host).
- **Worktree path:** shown with a copy button only. "Open in editor or file manager" actions would be local-only; remote would need an `ssh` URL or an editor remote integration.
- **Data dir:** displayed from `AppInfo.host`, never computed by the UI.
- **`claude` and `git`:** must be installed and logged in on the host; `app_info.tools` reports it per host.

Deliberately left out of phase 1: `orquestra serve`, any socket listener, the SSH tunnel management in the desktop app, connection profiles, reconnect logic, client-persisted cursors, the directory-listing API, and multi-client concurrency rules (two UIs on one daemon). The wire protocol choice is open question 1:

| Option | Fit |
| --- | --- |
| JSON-RPC 2.0 over a Unix socket, forwarded with OpenSSH stream-local forwarding (`ssh -L local.sock:/run/orquestra.sock`) | Requests map to `ApiRequest` methods; subscriptions as server notifications; nothing listens on TCP at all |
| WebSocket on `127.0.0.1`, forwarded with `ssh -L` | Familiar framing, browser-compatible if ever needed; needs a TCP port and a per-run token on shared servers |
| JSON-RPC over the stdin/stdout of `ssh host orquestra attach`, a thin relay into the persistent daemon's Unix socket | The daemon still outlives the SSH session (the relay ends, the daemon does not); works with any SSH setup the user's `git` already uses (jump hosts, agents), and needs no forwarding feature that a server may disable (`AllowStreamLocalForwarding`) |

Not decided here: the choice is tracked in `OPEN_QUESTIONS.md` ("Which wire protocol connects the desktop app to a remote daemon?"), whose current leaning is the `attach` relay. Either way the daemon listens only on a Unix socket, and the messages are the `api` types unchanged.

### 13. Rollout

- No feature flag: the app has no users and nothing to keep working. Each task in the implementation order is a self-contained, mergeable step; the UI keeps today's empty state until task 13 replaces it.
- Revert: revert the task's commits. The database is new (schema v1); later schema changes follow 3.6 (backup before migrating, refuse newer schemas).
- Requires the user's approval before merging, per the global instructions: the new `.cargo/config.toml`, the CI changes in tasks 2 and 3, and the ESLint rule change in task 12.

## Alternatives considered

| Decision | Chosen | Rejected and why |
| --- | --- | --- |
| UI stream transport | Tauri `Channel` per subscription | Tauri events: documented as not for high throughput or low latency, may process out of order; the cursor protocol needs ordered delivery |
| Tauri command surface | One `api_call` dispatching `ApiRequest`, plus subscribe, unsubscribe and the picker | One Tauri command per method: finer capability grain, but every method duplicated in `src-tauri` and in `bridge.ts`, and a second, different client path for remote. The UI needs every API method anyway, so per-method permissions would grant the same set. |
| Log tables | One `events` table for agent events and runner records, one per-worker `seq` | Separate lifecycle table: in-order panel reads would need a merge by timestamp, which is ambiguous at millisecond resolution |
| Who assigns sequence numbers | The writer thread | The runner with an atomic counter: the orchestrator also writes entries (cancel), so allocation and send must be atomic across tasks, which needs a lock held across an `await` |
| Publish point | After commit | Before commit (lower latency by a few ms): the UI could show an entry that a crash then loses, breaking "stored before shown" and replay fidelity |
| Writer batching | 16 ms window from the first message, cut short by acks | One transaction per line: too slow for 8 streams; natural batching (whatever queued during the last commit): unpredictable UI rate and no bound on the wait under load |
| Git | git CLI | `git2`, `gix` (section 6.1) |
| Live denial signal | `tool_result_meta[].permission_decision.decision == "reject"` | `system`/`permission_denied` line: also present in the fixture but undocumented in the contracts doc and carries no input; using both would double count |
| Allowlist in `LaunchRequest` | Provider-neutral command prefixes; the adapter renders `Bash(<prefix> *)` | Raw Claude permission rules: leaks Claude syntax into the orchestrator and the UI, and Codex (phase 2) has no such syntax |
| IDs | UUID v4, short id = first 8 hex | UUID v7: its leading hex digits are a timestamp, so short ids of orchestrations created close together would collide |
| Fake agent | Dedicated Rust binary crate, scenario sent as the brief on stdin | Shell script: Unix only, harder to make honor signals and long lines precisely. Bin target inside `orquestra-core`: pulls test-only dependencies (signal handling) into the core crate. A test-only `AgentAdapter`: would not exercise `ClaudeCodeAdapter::launch_spec` and the real flags. |
| Fake agent configuration | JSON scenario on stdin | Environment variables: tests run in parallel in one process and `set_var` is `unsafe` in edition 2024 (`unsafe` is forbidden) |
| Frontend state | Hand-written store plus `useSyncExternalStore` | Zustand, Redux Toolkit, React context (9.3) |
| Virtualization | `@tanstack/react-virtual` | `react-virtuoso`: built-in tail following, but heavier and opinionated about markup; hand-rolled: variable row heights and measurement are the hard part |
| Live cost | Built-in price table, estimate labeled | No live cost until the result: contradicts rule 13 |
| CLI orchestration file | JSON of `NewOrchestration` | TOML: nicer multi-line briefs but a second format to keep in sync with the API |
| Desktop E2E | Not in phase 1; core and CLI end-to-end tests with the fake agent, Vitest, Xvfb visual check | WebDriver now (`tauri-driver` on Linux and Windows only, not macOS): UI still changing fast; the behavior it would check is already covered headlessly. Revisit after task 16 (Testing). |

## Trade-offs

- **Single `api_call` command:** gains one contract for local and remote and no duplicated wrappers; gives up per-method Tauri permissions (acceptable: the UI is the API's only local client and needs all of it).
- **Writer as sequencer and publish-after-commit:** gains strict ordering, atomic raw line plus events, and "the UI shows only stored data"; costs up to 16 ms of added latency and one thread that every write passes through (far from its limit at 8 workers).
- **git CLI:** gains exact git semantics and no C build; costs a process per call and parsing of porcelain output.
- **Interrupted, not resumed:** safe and simple (nothing spends money on its own after a restart); the user must start a new orchestration to rerun until phase 3.
- **Orphan cleanup only verified on Linux:** a crashed app on macOS or Windows may leave a worker running; the panel says so instead of guessing.
- **Truncating in views at 16 KiB:** keeps IPC and rendering fast; full content is one request away.
- **Price table:** live cost needs maintenance and can drift; the final cost always comes from the provider.
- **One process per data dir:** the desktop and a headless `orquestra run` cannot share a data dir at the same time; the CLI can use its own `--data-dir`.

## Testing

Fixtures stay real recordings (`crates/orquestra-core/tests/fixtures/claude_code/`). Process-level tests use the fake agent, never the real CLI.

### Fake agent (`crates/orquestra-fake-agent`)

A binary that `ClaudeCodeAdapter::with_program(<path>)` launches instead of `claude`. It accepts the real Claude Code arguments, reads stdin to EOF and parses it as a JSON scenario:

```json
{ "fixture": "/abs/path/permission_denied.jsonl", "delay_ms": 5,
  "stdout_before": ["not json", "<bytes:ff fe>"], "huge_line_bytes": 0,
  "stderr": ["warning: something"], "write_files": [{ "path": "out.txt", "content": "x" }],
  "commit": false, "hang": false, "ignore_term": false, "spawn_background_child": false,
  "echo_invocation": true, "exit_code": 0 }
```

- Replays the fixture lines to stdout (with `delay_ms` between them), optionally after extra raw lines (non-JSON, invalid UTF-8, a huge line).
- `write_files` writes into its cwd without any stream event (a shell write); `commit` runs `git add -A && git commit` in its cwd.
- `hang` sleeps until killed; `ignore_term` ignores `SIGTERM` (through `signal-hook`, safe API) to test the forced kill; `spawn_background_child` leaves a child holding stdout open to test pipe draining and group kill.
- `echo_invocation` prints one stderr line `fake-agent-invocation {"args":[...],"stdin_bytes":N}` so tests assert the flags and the allowlist.
- A brief that is not a JSON scenario exits 2 with a message on stderr.

Test helper `crates/orquestra-core/tests/support/fake_agent.rs` (shared by core unit tests, core integration tests and CLI tests, which include it with `#[path = ...]`): builds the binary once per test process (`OnceLock`, `$CARGO build -p orquestra-fake-agent --locked --message-format=json`) and returns the `executable` path from cargo's output, so `cargo test -p orquestra-core` works on its own and target-dir overrides are respected. Also: `temp_repo()` (git init, one commit, temp data dir) and `wait_for(predicate, timeout)` over a subscription.

### Per module

| Module | Tests (cases) |
| --- | --- |
| `adapter/claude_code.rs` (unit + `tests/claude_code_adapter.rs`) | Allowlist rendered as one `--allowedTools=Bash(<p> *)` per entry, after the existing flags; invalid entries (empty, parentheses, control chars, duplicates) rejected; isolation flags unchanged; `permission_denied.jsonl` gives one `PermissionDenied` with the python command and one `permission_denials` entry; other fixtures give none; `RunResult` without `permission_denials` in old JSON still deserializes |
| `event.rs` | Serde round trip of every variant; `PermissionDenied` JSON shape (`kind: "permission_denied"`) |
| `slug.rs` | ASCII, punctuation runs, non-ASCII only gives `task`, 48-character cut, collisions `-2`, `-3` in order |
| `state.rs` | Full transition table (allowed and rejected); `classify_exit` table of 4.4 |
| `live.rs` | Latest usage per `message_id` summed (the `write_edit.jsonl` sequence); last step for message, command, tool call; 200-character cut; denials appended |
| `pricing.rs` | Known model gives an estimate; unknown model gives `None` |
| `git.rs` (temp repos, real git) | Not a repo, bare, no commits refused; root from a subdirectory; dirty: modified, staged, untracked, rename with `-z`; clean; `add_worktree` creates the branch at the base commit outside the repo; existing branch and existing path refused with nothing overwritten; `changed_files` with a commit on the branch, staged, unstaged, untracked, deleted, a file written without any event; paths with spaces and non-ASCII |
| `store` (unit, temp dir) | Migrations `validate()`; fresh open has `user_version = 1`; newer version refused with `SchemaTooNew`; backup file created before migrating a non-empty database; lock: a second open fails with `AlreadyRunning`; writer: raw line and its events commit together, raw line first, `raw_line_seq` set; `seq` per worker gapless and ordered across runner and orchestrator writes; `id` strictly increasing; batches cut by the window, the cap and acks; invalid transition rejected; every row change sets `last_event_id`; invalid UTF-8 line stored byte-exact |
| `runner` (unit, fake agent) | Success from `bash_tool.jsonl`; brief arrives on stdin; flags and allowlist in the invocation; non-zero exit; result error (`model_error.jsonl`); no result; program not found gives `cli_not_found` and `install_cli`; non-JSON and invalid UTF-8 lines give `parse_error` and the worker still succeeds; a 10 MiB line is stored in full; stderr lines recorded; cancel: `SIGTERM` honored gives `cancelled`; `ignore_term` killed after `kill_grace` (shortened); external `SIGKILL` gives `failed(killed_by_signal)`; background child: run still ends, child killed; final totals replace estimates |
| `orchestrator` (unit, fake agent) | Concurrency 2 with 5 hanging workers: never more than 2 running, start order = position; cancel queued: never spawned (no `spawned` entry); repository deleted while running: running workers `failed(repo_missing)`; base commit fixed even when the repository gets a new commit mid-run; recovery: rows left `running`/`queued` become `interrupted` with earlier entries unchanged; shutdown marks active workers `interrupted` |
| `api` (integration, `tests/api_*.rs`, public API only) | Validation table of 5.4 with field errors; dirty without confirmation refused, with confirmation accepted and `dirty_at_start` stored; every `ApiRequest` gets the `ApiResponse` with the same method tag; subscription: catch-up from 0 equals the stored log, then live batches, no duplicates or gaps across the switch; subscribe from a mid cursor; forced lag (tiny broadcast capacity in a test config) recovers without gaps; `entries` scopes filter entries but not summaries; truncation at 16 KiB with `get_log_entry` full; `cancel_worker` on a final worker gives `conflict` |
| ts-rs | `cargo test -p orquestra-core export_bindings` writes `src/bindings/`; CI fails when the committed files differ (Verification) |
| CLI (`crates/orquestra-cli/tests/run.rs`, real binary, fake agent, temp repo and data dir) | `run` with two tasks succeeds, exit 0, branches `orquestra/<short>/<slug>` exist, worktrees under the data dir, user's `HEAD`, branch, index and `git status` unchanged; a failing task gives exit 1; invalid file gives exit 2 with field errors; `--json` lines parse as `StreamMessage`; `list`, `show`, `log --raw` after the run; restart scenario: `run` killed with `SIGKILL` mid-run (fake agent `hang`), then `show` reports `interrupted` and the earlier entries |
| Tauri shell (`src-tauri`, unit) | Data dir resolution order (env override, then the Tauri path); subscription registry replaces per window label. The commands themselves are one-line pass-throughs covered by the API tests. |
| Frontend: `lib/appStore.ts` | `applyBatch`: upsert by newer `last_event_id`, stale rows ignored, duplicate and old entries dropped, `seq` gap triggers a refetch, totals; bootstrap order (list, then subscribe from its cursor); focus change resubscribes from the store cursor; raw lines paged on demand, refreshed when the open worker's log grows, dropped when another worker opens; `get_log_entry` and `get_raw_line` pass-throughs; board selectors; the shared clock runs only while subscribed |
| Frontend: `lib/validation.ts`, `lib/format.ts` | Rules 1, 5, 8, 9a mirrored; token, USD, elapsed, short SHA formats |
| Frontend: components (Vitest + Testing Library, `fakeTransport`) | `NewOrchestrationPage`: Start disabled until goal, valid repository and valid subtasks; duplicate title error; reorder; repository refusal message; dirty dialog then create with `confirm_dirty`; server field errors shown. `WorkerCard`: all rule 12 fields, "est." until final, bypass warning, denial count. `Board`: grouping. `WorkerPanel`: tabs, Cancel only while active, path and branch, hints, denied commands, changed files after end. `EventStream`: renders each entry kind, "Show full" fetches the entry; virtualization renders a window of rows (element sizes mocked in jsdom). `OrchestrationList`: empty, loading, error, items. |
| Frontend: bridge | No module except `bridge.ts` imports `@tauri-apps/*` (ESLint rule); `npm run typecheck` checks `ResultOf<M>` against the generated unions |

### Business rule coverage

| Rule | Tests |
| --- | --- |
| 1 | api validation (goal, repo, tasks); `NewOrchestrationPage` Start disabled |
| 2 | git: not a repo, bare, no commits; api repo error codes; form refusal message |
| 3 | orchestrator: base commit fixed despite a new commit; git: worktree at base; CLI `show` base commit |
| 4 | git dirty cases; api dirty without/with confirmation; dirty dialog component |
| 5 | api title/brief validation and duplicates; slug collisions; runner: brief on stdin |
| 6 | git branch naming; CLI: user's branch, index and working tree unchanged |
| 7 | git: worktree outside the repo; CLI: worktrees under the data dir |
| 8 | orchestrator concurrency and order; api concurrency bounds |
| 9 | adapter isolation flags; api `permission_mode`; `WorkerCard.test.tsx` and `OrchestrationHeader.test.tsx` bypass warning; `WorkerPanel.test.tsx` badge |
| 9a | adapter allowlist rendering and validation; api allowlist validation; `OrchestrationHeader.test.tsx`: the list is read-only (no field, no button), empty state explains the default; no API method mutates it |
| 10 | state transition table; store rejects invalid transitions |
| 11 | `classify_exit` table; runner exit, result error, no result, not found |
| 12 | `WorkerView` mapping (api); `WorkerCard.test.tsx` (every field, queued, no usage, long last step, ticking elapsed time); `Board.test.tsx` (five columns, counts, task order) |
| 13 | live usage per message id; runner final totals replace estimates; store and list totals; "est." label on `WorkerCard` and in the `OrchestrationHeader` totals (estimate, partial) |
| 14 | store log order; `EventStream.test.tsx` and `entryDisplay.test.ts` (every entry kind, command with its output, "Show full", virtualized window, tail following); `RawLines.test.tsx` |
| 15 | store raw line before events; runner parse errors do not stop the worker; long line stored in full |
| 16 | git `changed_files` cases including shell writes; runner records `changed_files`; `ChangedFiles.test.tsx` and the panel tab (list with a count after the end, placeholder before) |
| 17 | runner cancel with `SIGTERM` and forced kill; orchestrator cancel queued never spawns; `WorkerPanel.test.tsx`: Cancel only while queued, starting or running, confirmation, `cancel_worker` through the store, "Cancelling..." then the cancelled state, conflict and failure toasts |
| 18 | CLI: worktrees and branches remain after success and failure; `WorkerPanel.test.tsx`: path and branch with copy buttons that copy |
| 19 | orchestrator recovery; CLI kill and restart scenario; card and panel say the app closed (`WorkerCard.test.tsx`, `WorkerPanel.test.tsx`) |
| 20 | adapter `PermissionDenied` and `permission_denials`; runner denials on the row; `WorkerCard.test.tsx` count with plural, `DenialsList.test.tsx`, `WorkerPanel.test.tsx` list; the denial row in `entryDisplay.test.ts` |

Edge cases: `claude` missing (runner not found, hint), repository without commits (git, api), dirty tree (rule 4 tests), same slug (slug), branch or path exists (git, runner), provider budget (`result_error` classification with the provider's message), long lines (runner, api truncation), killed from outside (runner), non-JSON stdout (runner), repository deleted (orchestrator).

### Desktop UI checks

- Vitest for components and the store (above).
- Visual check in the real WebView with Xvfb, as in `src/CLAUDE.md`, light and dark (`GTK_THEME=Adwaita:dark`), with `ORQUESTRA_DATA_DIR` pointing at a data dir prepared by `orquestra run` with the fake agent (succeeded, failed, cancelled, interrupted workers, denials, long lines), so every state is reproducible without spending tokens.
- WebDriver end-to-end tests are not added in phase 1; revisit once the screens are stable, starting in `test/e2e/` with `tauri-driver` on Linux.

## Implementation order

Each task is one PR, reviewable on its own, with `cargo fmt`, clippy and tests green.

1. **Core types: allowlist and permission denials.** Stack: backend-rust. Files: `crates/orquestra-core/src/{event.rs,adapter/mod.rs,adapter/claude_code.rs}`, `tests/claude_code_adapter.rs`, `docs/concepts/agent-cli-contracts.md`. Depends on: none. Done when: `PermissionDenied`, `RunResult::permission_denials` and `LaunchRequest::allowed_commands` exist with tests, including `allowlist_two_rules.jsonl` (two accepted commands, one denial). The multi-rule form and the `system`/`permission_denied` line are already verified and documented (2026-11-07).
2. **ts-rs export and CI check.** Stack: backend-rust. Files: core `Cargo.toml`, derives on `event.rs` and `adapter/mod.rs`, `.cargo/config.toml`, `src/bindings/`, `eslint.config.js` (ignore bindings), `.github/workflows/core.yml` (check step, `src/bindings/**` in paths). Depends on: 1. Done when: `cargo test -p orquestra-core export_bindings` regenerates identical files; `u64` fields are `number`; CI fails on a stale binding.
3. **Fake agent crate and test support.** Stack: backend-rust. Files: `crates/orquestra-fake-agent/`, root `Cargo.toml` (member and default member), `crates/orquestra-core/tests/support/`, `.github/workflows/core.yml` (test the new crate). Depends on: 1. Done when: every scenario option works, covered by the crate's own tests; the helper builds and locates the binary from a clean target dir.
4. **Store.** Stack: backend-rust. Files: `src/store/{mod.rs,writer.rs,read.rs,migrations/0001_initial.sql}`, data dir and lock. Depends on: 1. Done when: store tests in Testing pass, including batching, sequencing, lock, schema checks and backup.
5. **Git module.** Stack: backend-rust. Files: `src/git.rs`, `src/slug.rs`. Depends on: none. Done when: git and slug tests pass on temp repositories.
6. **Decided 2026-11-07, as recommended.** **Runner and live state.** Stack: backend-rust. Files: `src/{runner.rs,live.rs,pricing.rs,state.rs}`. Depends on: 3, 4, 5. Done when: runner tests pass, including cancellation, forced kill, background child and parse warnings; Windows job-object behavior noted (open question 5).
7. **Decided 2026-11-07, as recommended.** **Orchestrator.** Stack: backend-rust. Files: `src/orchestrator.rs`. Depends on: 6. Done when: concurrency order, queued cancel, repository watcher, recovery and shutdown tests pass.
8. **Decided 2026-11-07, as recommended.** **Core API and subscription.** Stack: backend-rust. Files: `src/api/{mod.rs,types.rs,dispatch.rs,subscription.rs}`, `src/lib.rs` visibility, `tests/api_*.rs`, regenerated `src/bindings/`. Depends on: 2, 7. Done when: api tests pass, internals are `pub(crate)`, bindings regenerated and committed.
9. **Decided 2026-11-07, as recommended.** **Headless CLI.** Stack: backend-rust. Files: `crates/orquestra-cli/src/main.rs` (split into `src/commands/` as it grows), `crates/orquestra-cli/tests/run.rs`. Depends on: 8. Done when: CLI tests pass, including the kill and restart scenario.
10. **Decided 2026-11-07, as recommended.** **Real-run check and fixtures.** Stack: backend-rust. Files: new fixture in `tests/fixtures/claude_code/` (not logged in), `docs/concepts/agent-cli-contracts.md`, `pricing.rs` values. Depends on: 9. Done when: the headless scenario in Verification passes with real Claude Code; open questions 3 and 4 answered in the docs.
11. **Decided 2026-11-07, as recommended.** **Tauri transport.** Stack: backend-rust. Files: `src-tauri/{Cargo.toml,build.rs,capabilities/default.json,src/lib.rs,src/commands.rs,src/subscriptions.rs}`. Depends on: 8. Done when: `cargo clippy -p orquestra-desktop` is clean; the app starts, opens the database in the data dir, refuses a second instance with a clear dialog, and shuts workers down on exit.
12. **Frontend bridge and store.** Stack: frontend-react. Files: `src/lib/{bridge.ts,appStore.ts,validation.ts,format.ts}`, `src/hooks/useAppStore.ts`, `src/test/fakeTransport.ts`, `eslint.config.js` (restricted imports), `package.json` (`@tanstack/react-virtual` exact). Depends on: 8 (bindings), 11. Done when: store, validation and format tests pass; lint, typecheck and tests green.
13. **Decided 2026-11-07, as recommended.** **App shell and orchestrations list.** Stack: frontend-react. Files: `src/App.tsx`, `src/pages/AppShell.tsx`, `src/components/orchestrations/`, `src/ui/`, `src/styles/tokens.css`, `DESIGN_SYSTEM.md`. Depends on: 12. Done when: empty, loading, error and populated list render in Vitest and in the Xvfb check.
14. **New orchestration screen.** Stack: frontend-react. Files: `src/pages/NewOrchestrationPage.tsx`, `src/components/new-orchestration/`. Depends on: 13. Done when: component tests pass; an orchestration started from the form runs with the fake agent in the desktop app.
15. **Orchestration view and board.** Stack: frontend-react. Files: `src/pages/OrchestrationPage.tsx`, `src/components/board/`. Depends on: 13. Done when: component tests pass; cards update live with eight fake workers without visible lag.
16. **Worker panel.** Stack: frontend-react. Files: `src/components/worker/`. Depends on: 15. Done when: component tests pass; event stream, raw lines, changed files, denials, hints and cancel work against the fake agent; tail following and "Show full" work on a long run.
17. **End-to-end check and docs.** Stack: frontend-react. Files: `docs/concepts/architecture.md` (mark built parts, `LogEntry` instead of `LoggedEvent`), `PRD.md` phase table (spec link), `TASKS.md`, `README.md` (worktree cleanup, limitations), bugs found in `docs/backlog/`. Depends on: 10, 16. Done when: the full Verification passes, including the manual desktop scenario.

## Verification

Commands (all green):

```
cargo fmt --all --check
cargo clippy -p orquestra-core -p orquestra-cli -p orquestra-fake-agent --all-targets --locked -- -D warnings
cargo test -p orquestra-core -p orquestra-cli -p orquestra-fake-agent --locked
rm -rf src/bindings && cargo test -p orquestra-core export_bindings --locked \
  && git diff --exit-code -- src/bindings && test -z "$(git status --porcelain -- src/bindings)"
npm run lint && npm run typecheck && npm test && npm run build
cargo clippy -p orquestra-desktop --all-targets --locked -- -D warnings
```

Headless scenario with real Claude Code (task 10, costs a few cents with `haiku`):

1. Throwaway repository outside the project: `git init /tmp/orq-demo && cd /tmp/orq-demo && echo "# demo" > README.md && git add . && git commit -m init`.
2. `orchestration.json`: goal, `repo_path: "/tmp/orq-demo"`, `concurrency: 2`, `model: "haiku"`, `allowed_commands: ["node -e"]`, three tasks: one writes a file with the `Write` tool, one creates a file through a shell redirect, one runs `node -e "console.log(7)"` and then `python3 -c "print(42)"`.
3. `cargo run -p orquestra-cli -- run orchestration.json --data-dir /tmp/orq-data`: exit 0; at most two workers running at once; the third task shows one denial (`python3 -c ...`) and still succeeds; every worker's changed files include its file, including the shell-written one; final cost and tokens printed per worker and in total.
4. `git -C /tmp/orq-demo status` clean, current branch unchanged; `git -C /tmp/orq-demo branch --list 'orquestra/*'` shows three branches; worktrees under `/tmp/orq-data/worktrees/<short id>/`.
5. `orquestra show <id> --data-dir /tmp/orq-data` and `orquestra log <worker id> --raw` match what was printed live.
6. Cancel: a task with a long brief, Ctrl-C during the run: workers end `interrupted`, `show` lists them after the restart.
7. Missing CLI: `--claude-program /nonexistent`: worker `failed(cli_not_found)` with the install hint.

Manual desktop scenario (X11 forwarding over SSH, or Xvfb with screenshots), on a real repository with real Claude Code:

1. `npm run tauri dev`; the list shows the empty state, or the headless run from above when sharing its data dir.
2. New orchestration: pick the repository with Browse; a dirty repository shows the warning and requires confirmation; an empty goal, a duplicate title or a non-git folder keeps Start disabled with the reason visible.
3. Start four subtasks with concurrency 2: cards move Queued, Running, then Succeeded or Failed; tokens and cost show "est." while running and change to final values at the end; the header total equals the sum of the cards.
4. Open a running worker: events stream live within a fraction of a second, the list follows the tail, raw lines match, a long tool output shows "Show full".
5. Cancel a running worker: it reaches `cancelled` within 5 s; cancel a queued one: it never starts.
6. A denied command shows the count on the card and the command in the panel.
7. Quit the app while a worker runs: a confirmation names the running workers; cancel keeps the app open, confirm quits. Start it again: the worker is `interrupted` and its earlier events are shown as they were.
8. Bypass opt-in: the warning shows on the orchestration and every card.
9. Check both themes and an eight-worker run for layout problems and lag, as `src/CLAUDE.md` describes.

## Open questions

1. **Remote wire protocol** (non-blocking, decide in the remote phase): tracked in `OPEN_QUESTIONS.md`; options in section 12.
2. **Multiple `--allowedTools` rules:** resolved 2026-11-07. Repeated `--allowedTools=<rule>` arguments work, and the ` *` wildcard matches the bare command (fixture `allowlist_two_rules.jsonl`).
3. **Price table for live cost estimates** (task 10): which models and prices, taken from the official pricing page, and how they are updated. Recommendation: a small table of current Claude models in `pricing.rs`, with unknown models showing "-" until the final cost.
4. **"Not logged in" output** (task 10): record a fixture (for example with an empty `CLAUDE_CONFIG_DIR`) to see whether the CLI prints an `init` line, a result error or only stderr, and make the `log_in` hint precise.
5. **Windows and macOS process handling**: no graceful terminate on Windows (the job object kill is immediate), and orphan verification after a crash exists only on Linux. Recommendation: accept for phase 1 (development and CI are Linux) and revisit when Windows and macOS builds are tested.
6. **Repository hooks during `git worktree add`** (product): let the repository's `post-checkout` hook run, as it would for the user, or disable hooks for worktree creation. Recommendation: let them run, and record their failure as a worktree error.
7. **Untracked files and rule 4** (product): do untracked (not ignored) files make the working tree dirty? Recommendation: yes, they are also missing from the base commit.
8. **Queued workers after a restart** (product): rule 19 names running workers; this design also marks queued ones `interrupted` instead of starting them on the next launch. Recommendation: interrupted, so nothing spends money on its own.
9. **Closing the app while workers run** (product): close immediately (workers stop and become `interrupted`) or ask for confirmation first. Recommendation: confirmation dialog naming the number of running workers.
10. **Persisted drafts** (product): the plan lists a "draft" state; this design keeps drafts only in the form until Start. Recommendation: no persisted drafts in phase 1.
11. **Board grouping** (product): five columns (Queued, Running, Succeeded, Failed, Stopped) for seven states. Recommendation: as proposed.
12. **Minimum git version**: the commands used need a reasonably recent git; the exact floor is not verified. Recommendation: test on the oldest git shipped by the supported Linux distributions and macOS, then refuse older versions in `app_info` with a clear message.
13. **Submodules** (product): worktrees do not initialize submodules. Recommendation: document it as a phase 1 limitation; consider `git submodule update --init` per worktree later.
14. **Design system before UI work**: `DESIGN_SYSTEM.md` is an empty template and `tokens.css` is provisional (`TASKS.md`). Recommendation: fill it with the `design-system` skill before task 13.
15. **Capability identifiers for app commands** (verify in task 11): the exact identifier format that `AppManifest::commands` generates for use in `capabilities/default.json` (`allow-api-call` is assumed).
16. **`Channel::send` after a webview reload** (verify in task 11): whether sending to a channel whose page has reloaded returns an error. The per-window subscription replacement covers either case, but forwarding tasks should end promptly.

## Addendum 2026-11-07: implementation of step 4 (store)

Decisions taken while building the store, where the code differs from the text above:

- **Writer without a tokio runtime (4.1).** The writer does not call `Handle::block_on`, which cannot drive timers on a `current_thread` runtime. It takes the first message of a batch with `blocking_recv`, then gathers more with `try_recv` (sleeping at most 1 ms while the channel is empty) until the 16 ms window, the cap or an acked message closes the batch. The store works under any runtime flavor, and `Orquestra::open` no longer needs to hand the store a runtime handle.
- **`rusqlite` 0.40.2, not 0.41.1 (4).** `rusqlite_migration` 2.6.0, the latest, requires `rusqlite ^0.40`, and two `rusqlite` versions cannot link SQLite twice. Both move together. The extra feature `fallible_uint` range-checks `u64` columns.
- **Acks after the publish (4.2).** An ack means "committed and published", so a caller woken by its ack already finds the batch on the subscriptions it opened earlier.
- **Nothing to publish, nothing sent.** A commit that added no entry and changed no row (for example a raw line whose parser yielded nothing) sends no batch.
- **A line without events never patches a row.** Its patch is dropped with a warning, keeping the rule that every row change comes with a log entry (section 1), which cursor catch-up depends on.
- **`finished_at` from any final transition.** The writer sets `orchestrations.finished_at` (and its `last_event_id`) when a transition leaves no active worker; recovery gets it for free. Recovery also sets `ended_at` on the workers it interrupts, queued ones included.
- **Extra messages and types.** `WriteMsg::Flush` and `WriteMsg::Shutdown`; `Transition` carries an optional `message`, and a failure reason fills `failure` on the row; `OrchestrationInsert` and `WorkerInsert` keep meaningless columns out of create inputs; `OpenError` lives in `store` until the API module exists (step 8).
- **Readers.** `Store::reader()` opens a fresh read-only connection per call; the pool of 4 can replace it without changing callers.

## Addendum 2026-11-07: implementation of step 5 (git and slugs)

- **`git worktree add` can leave a branch behind.** When the target path exists and is not empty, git 2.55 refuses (exit 128, nothing in the path is touched) but has already created the new branch. The runner's checks under the per-repository mutex (4.3, step 3) must therefore test the path before calling `add_worktree`, not rely on git's refusal. git creates missing parent directories of the worktree path and reuses an existing empty directory.
- **Repository root.** `repo_root` checks `--is-bare-repository` before `--show-toplevel` (which fails in a bare repository), and also reports the inside of a `.git` directory as `Bare`. Every git child runs without the inherited repository-selecting variables (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE` and five more), so a hook or wrapper that starts Orquestra cannot redirect its calls.
- **Slug collisions.** Each title first gets its own natural slug when it is free; only true duplicates take `-2`, `-3`, ... in written order, skipping suffixes that another title's natural slug already uses. "Fix", "Fix", "Fix 2" give `fix`, `fix-3`, `fix-2`: no title loses its natural slug to another title's suffix. Every slug stays within 48 characters.
- **Paths.** A path git prints that is not valid UTF-8 is a typed error (`NonUtf8Path`), since the app's paths are strings end to end. No timeout is applied to git calls; the runner can wrap them.

## Addendum 2026-11-07: implementation of step 6 (runner and live state)

- **Stop reasons.** `run_worker` takes a `StopSignal` (a `CancellationToken` plus a reason set once: `Cancel`, `RepoMissing`, `Shutdown`) instead of a bare token. `classify_exit(stop, exit, result, session_started)` maps the three reasons to `cancelled`, `failed(repo_missing)` and `interrupted(app_closed)` before the exit-based rows of 4.4, and returns the message and hints with the state.
- **`cancel_requested` for every stop.** The runner records `cancel_requested` and sets `cancel_requested_at` for all three reasons; the final `state_changed` entry carries the reason that tells them apart.
- **Order of steps 3 and 4.** `launch_spec` is built before the worktree is created, so an invalid request (`failed(spawn_failed)`) leaves no worktree behind. A stop that arrives before the spawn ends the worker without spawning.
- **Process groups.** No `nix` dependency: `process-wrap`'s `ChildWrapper::signal(15)` is `killpg(SIGTERM)` and `start_kill()` is `killpg(SIGKILL)` on the stored group id, which stays valid after the leader was reaped (`ESRCH` when the group is empty is ignored). The group is also killed if the run future is dropped (`ProcessGuard`), because `KillOnDrop` alone kills only the leader.
- **Pipe draining.** After the leader exits the runner waits `pipe_drain` for both pipes, always kills the group, waits `pipe_drain` once more for the pipes to close, then aborts the readers.
- **Truncated lines.** A line above `max_line_bytes` is stored cut and flagged, and is not parsed (a partial JSON object would only produce a misleading error): its `parse_error` says so. A cut stderr line gets the suffix ` [line truncated]`.
- **Costs.** `LiveState` sets `usage_final` on `Completed`; `cost_final` only when the provider reported a cost. A result without cost keeps the estimate from the final usage, flagged as an estimate. Usage events without a `message_id` are each counted as a call of their own. `pricing::DEFAULT_PRICES` is empty until step 10 (open question 3).
- **Git timeout.** One `git_timeout` (300 s) bounds `git worktree add` and `changed_files`.
- **Windows.** Designed around `JobObject` plus `KillOnDrop`: a stop kills the whole job at once, with no grace period. Neither built nor tested for Windows yet, since there is no Windows toolchain or CI job (open question 5).

## Addendum 2026-11-07: implementation of step 7 (orchestrator)

`src/orchestrator/` (`mod.rs`, `dispatch.rs`, `registry.rs`, `recovery.rs`, `validate.rs`, `tests.rs`) is crate-private; the public `api` (step 8) wraps it. Where the code differs from 4.5 and 4.7, or where the text was silent:

- **A claim in memory decides who writes a queued worker's next transition.** 4.5 lets the writer arbitrate between `queued -> cancelled` and `queued -> starting`. That is not enough: `starting -> cancelled` is also in the table, so a cancel that reached the writer after the runner's `starting` would have been accepted and would have marked a live worker `cancelled` while its process ran. Each active worker therefore has a `WorkerSlot` with an atomic claim (queued, started, settled). The dispatcher takes `claim_start` right before it spawns the runner; cancel, shutdown and the repository check take `claim_settle`. Exactly one succeeds, and only the winner writes. A cancel that loses the claim (the worker already started) fires the stop signal with `Cancel` and the runner ends it `cancelled` (a stop before the spawn creates no process). The writer's table stays the second line of defense, and the runner no longer reports a refused `queued -> starting` as `failed(internal)`: it returns `WorkerOutcome::not_started` with the row's own state and creates and spawns nothing (test in `runner/tests.rs`). The hammer test runs 200 cancel-versus-dispatch races with a swept delay; in three runs of 150 pairs each side won many times (cancel 28-52, dispatcher 98-122), and in no case was a cancelled worker spawned or touched after its cancellation.
- **`starting` entries are committed in written order.** Spawning the runners in order is not enough: with concurrency above 1 the runner tasks race to send `Transition(starting)`, and a run showed the first two swapped. `WorkerContext` gained `started: Option<oneshot::Sender<()>>`, fired when the writer answered the `starting` transition (or dropped when the run ends first); the dispatcher waits for it before it acquires the permit for the next worker. This costs the commit latency of one transition per start (a few milliseconds).
- **Where tasks live.** Worker tasks belong to their dispatcher's `JoinSet` (spawned on the given runtime handle) and are reaped while the dispatcher waits for permits, so a panic is recorded promptly (`internal_error` entry plus `failed(internal)`, tested with an adapter that panics) and its permit is already released by unwinding. The registry (one `std::sync::Mutex`, never held across an await) holds the slots, the dispatcher and watcher handles and the per-repository mutexes; a worker's slot is removed by a guard when its task ends however it ends, the orchestration's entry (and the repository mutex when no other orchestration uses it) when its dispatcher ends or is aborted.
- **Repository checks.** The watcher and the dispatcher check the file system (the directory and its `.git` entry, a file for a linked worktree), not `git rev-parse`; only a definite "not found" counts as missing, any other error keeps the workers running. The runner's own check at the start of a run stays. The watcher stops every worker of the orchestration with `RepoMissing`, queued ones included (the dispatcher settles those as `failed(repo_missing)` when it reaches them or sees the reason), then ends; it also ends with the dispatcher (the orchestration has no active worker) or on shutdown.
- **Cancel.** Returns the worker row. A queued worker returns the `cancelled` row; a started one returns the row as it was when the stop was requested. `Conflict` also covers a worker whose settling another caller has just claimed. A worker with no slot and a final row is a `Conflict`; no row is `WorkerNotFound`.
- **Shutdown.** Sets the flag, fires every orchestration's halt token (dispatchers settle the workers they never started as `interrupted(app_closed)` and wait for their runners), stops every slot with `Shutdown`, aborts the watchers, awaits the dispatchers with the bound `kill_grace + 2 * pipe_drain + 10 s` and aborts what outlives it, then reads the rows of all slots and settles any worker still active in the database (the safety net for an aborted dispatcher), and finally takes the store out and runs `Store::shutdown` on the blocking pool. `Drop` does the non-blocking part (flag, halt, stop signals, abort watchers); the dispatchers go on settling in the background and the store closes when the last of them lets go. That last release usually happens inside a dispatcher task, so the shared state's own `Drop` hands `Store::shutdown` to the blocking pool when a runtime is current (review fix, 2026-11-07), instead of joining the writer on a runtime worker thread. Prefer `shutdown`.
- **Create.** The goal, the titles and the model are stored trimmed, briefs exactly as written, `repo_path` as the resolved top level (the input is trimmed before resolving). The git calls of the preflight are bounded by `git_timeout`. A relative `data_dir` is made absolute at `open` so worktree paths do not depend on git's working directory. The rows returned are re-read after the ack and before the dispatcher exists, so every worker is `queued`. A create that races a shutdown settles its new workers as interrupted and fails with `ShutDown`.
- **Validation.** Lengths count characters. Allowlist entries are checked one at a time against the entries accepted before them through `LaunchRequest::validate` (no copy of its rule list), so every bad entry and every repeated one is reported with its index. Field errors come back all at once, before git or the store is touched (tested: nothing is written).
- **Recovery.** Runs inside `Orchestrator::open` after the lock is taken. New `RunnerRecord::OrphanUnverified { pid }` (additive) carries the `may_still_be_running` hint patch so the row change has a log entry; `OrphanTerminated` carries nothing else. `nix` 0.31.3 (`signal` only, Unix only) provides `killpg` and `kill(pid, None)`. On Linux a process is the worker's when `/proc/<pid>/cwd` is the worktree or a directory below it (not only equal), a zombie or vanished pid is gone, anything else alive is unverified; without `/proc`, and on other Unixes, a live pid is only unverified; on Windows nothing is checked. Pids 0, 1 and values that do not fit a `pid_t` are never signalled. After `SIGTERM` to the group (its id is the leader's pid) and the grace, the group is killed with `SIGKILL` only if the leader is still alive and still provably the worker's (checked again). Leftover children of a leader that already exited are not hunted. The grace is the configured `kill_grace`. A record-only entry (`orphan_terminated`) changes no column, so it does not touch `last_event_id` (the writer skips an empty patch).
- **Lock patience (step 4 code).** `Store::open` now retries the lock for 250 ms before `AlreadyRunning`. The reason was a flake that the extra process spawning of these tests exposed in the existing store test `a_newer_schema_is_refused_and_the_file_is_left_alone` and in the new recovery test: a child forked by any thread in the process holds a duplicate of every open descriptor until its `exec`, so a lock released by dropping a store stays held for a few milliseconds. A real second instance still fails, 250 ms later.
- **`lib.rs`.** The `orchestrator` module is registered like the others. The `expect(dead_code)` attributes of the other modules were all kept: nothing is reachable from outside the crate until step 8, so every module (the orchestrator included) still has dead items, which the non-test build confirms (an unfulfilled expectation is a warning, and clippy with `-D warnings` is clean). Only their reason text changed to "used by the API from phase 1 step 8".
- **Not built.** Snapshots, `repo_missing` on summaries, subscriptions and ts-rs exports are step 8. The orchestrator exposes `subscribe()` and `reader()` for tests and for step 8 to build on.

What was verified: all tests of the orchestrator row of the Testing section run against the real store, real temporary git repositories and the fake agent on Linux (concurrency and start order checked after every committed log entry, cancel of queued, running, final and unknown workers, the race hammer, repository deleted and `.git` removed, base commit fixed, validation table, repository errors, dirty tree, slugs and branches, recovery with rows left running and queued, orphans terminated, kept alone, gone and zombie, shutdown with and without a stubborn agent, drop, an end-to-end run of two fixtures). Not verified: macOS and Windows (the orphan code outside Linux and the Windows job object are untested), a real Claude Code run, and a crash with the store dropped abruptly (recovery tests leave rows behind by writing through a store and dropping it, which flushes).

## Addendum 2026-11-07: implementation of step 8 (core API)

`src/api/` (`mod.rs`, `types.rs`, `dispatch.rs`, `subscription.rs`, plus `error.rs` and `views.rs`) is the only public entry besides `adapter` and `event`. Where the code differs from 5.1-5.4 or the text was silent:

- **Summaries follow their workers (the gap in 5.3).** An `OrchestrationSummary` aggregates counts and totals from its workers, but the orchestration row's `last_event_id` and the store's `CommittedBatch.orchestrations` only move when the row itself changes. Two decisions: (1) `OrchestrationSummary.last_event_id` is the newest `last_event_id` of the orchestration row and of all its workers, so the client's "newer wins" upsert works for summaries; (2) catch-up reads the orchestrations whose row OR any worker has `last_event_id > from` (new `read::orchestrations_changed_after`), and live forwarding recomputes, from the database, the summary of every orchestration that is in the batch or has a worker in it with `last_event_id` above the cursor already sent. The summary is read at forwarding time, so it can be newer than the batch it travels with (never older); the next batch carries the same or a newer one. Tested live and in catch-up with one worker finished and another hanging, so the orchestration row never changes.
- **Catch-up reads pages, not one transaction.** The first transaction reads the end `M`, the changed worker rows and summaries and the first page of entries; further pages (at most 1000 entries per `Batch`) are separate short reads of `after < id <= M`. Entries are immutable and ids never reused, so this equals one snapshot without holding a read transaction open for a slow client (which would stop WAL checkpoints). Rows travel in the first batch; a non-last batch has `cursor` = its last entry id, the last one `M`; then `CaughtUp { cursor: M }`.
- **`CaughtUp` is sent again after lag recovery** (the spec says it once). The client treats it as the end of every catch-up phase.
- **Live filtering.** A live batch with `cursor <=` the cursor already sent is dropped whole; otherwise entries with `id <=` it, out-of-scope entries and worker rows with `last_event_id <=` it are dropped. A batch with nothing left sends nothing (its cursor still advances inside the feed).
- **Feed task.** Each subscription is a task on the core's runtime feeding a bounded channel (64 messages) that `Subscription::next` pulls; a slow client makes the broadcast lag and the feed catch up again. Dropping the `Subscription` aborts the task; `shutdown` ends all of them (`next()` returns `None`). Subscribe validates before starting: `from` ahead of the log is `invalid_input` (field `from`), an unknown scope id is `not_found`.
- **Scope ids are typed** (`OrchestrationId`, `WorkerId`) instead of `Uuid`; `EntryScope` is `#[serde(tag = "scope")]`, `StreamMessage` is `#[serde(tag = "type")]` (`batch` flattens `LogBatch`, `caught_up`). `SubscriptionId(u64)` is allocated by the handle and returned by `Subscription::id()`.
- **`ApiError`** is `{ code, message, fields, details }`: `details` is a typed tag (`DirtyTree { dirty_count, dirty_paths }` for `dirty_tree_unconfirmed`). Codes: invalid_input, repo_not_found, repo_not_git, repo_bare, repo_no_commits, dirty_tree_unconfirmed, git_unavailable (git cannot be started), not_found, conflict (cancel of a final worker, a refused transition), shutting_down, internal (the cause is logged with `tracing`, the message is generic). A limit outside 1..=1000 on the two paged methods is `invalid_input` on `limit`.
- **Views.** `WorkerView.provider` stays a string (forward compatible). `OrchestrationSummary` also carries `dirty_at_start` (the tests and the UI need it). `permission_mode` is `OrchestrationPermissionMode` in TypeScript (`accept_edits | bypass_permissions`), because `PermissionMode` is taken by the adapter's enum, which also has `plan`. `Totals.is_estimate` is true when a worker that ran has non-final usage or a non-final cost; `cost_partial` when a worker that ran has no cost; a worker that never started counts for neither. `RawLineView.truncated` is true when the text was cut for a page or the stored line was cut by the runner's size guard (`byte_len` is the stored length). `LogEntryView` has the entry fields spelled out, no `flatten`. Cut strings: message text, tool output, command, error and denial summaries, stderr, parse and internal error messages, result text, and every string inside tool input JSON.
- **`create_orchestration`** builds its answer from the rows the orchestrator re-read before the dispatcher existed (every worker `queued`); its `cursor` is the newest `last_event_id` among them, not the end of the log. `cancel_worker` returns the `WorkerView` of the row the orchestrator returned.
- **`CoreConfig`** is `#[non_exhaustive]` with `CoreConfig::new(data_dir)` and public fields: `data_dir`, `claude_program`, `kill_grace`, `pipe_drain`, `max_line_bytes`, `git_timeout`, `batch_window`, `broadcast_capacity` (at least 1), `watcher_interval`. `OpenError` is the store's enum made public and re-exported by `api`; any other orchestrator failure during open (recovery) becomes `OpenError::Io` with the message.
- **`AppInfo`.** `claude_found` looks for the configured program as a path (when it has a directory part) or on `PATH` (with `PATHEXT` on Windows), requiring a file with an execute bit on Unix; nothing is spawned. The hostname uses `nix::unistd::gethostname` (workspace `nix` gained the `hostname` feature) with `HOSTNAME`/`COMPUTERNAME` and `unknown` as fallbacks. Paths in the views are strings.
- **Exports.** Id newtypes are `pub`, serialize as strings by hand (ts-rs does not parse `#[serde(transparent)]`) and export as `string`. The text enums, `RunnerRecord`, `EntryBody`, `LastStep`, `ChangedFile`, `WorkerHint`, `WorkerFailure`, `StateReason` and the orchestrator's `Limits`, `NewOrchestration`, `NewTask` and `FieldError` became `pub` + `TS` in their crate-private modules and are re-exported by `api`. `NewOrchestration`'s optional fields are `?: T | null` in TypeScript. No ts-rs feature was added. TypeScript shape: `ApiRequest = { "method": "app_info" } | { "method": "get_orchestration", "params": GetOrchestrationParams } | ...`, `ApiResponse = { "method": "app_info", "result": AppInfo } | ...`; `Extract<ApiResponse, { method: M }>["result"]` resolves per method (checked with `tsc` on a temporary file, including a negative case).
- **Dead code.** The `expect(dead_code)` attributes in `lib.rs` are gone. Items only tests use are `#[cfg(test)]` (`pricing::estimate`, `read::entries_after`, `Orchestrator::recovery` and `reader`); `WriteMsg::Flush` keeps a scoped `expect` (only store tests flush).
- **Tests.** `tests/api_{validation,wire,subscription,truncation,cancel,run}.rs` with helpers in `tests/api_support/`. Beyond the list in Testing: subscribe validation, pages `more`/`last_seq`, 1000-entry splitting (2300 junk lines), live scope filtering, `repo_missing` on read, a second handle refused, subscriptions ending at shutdown, reopening the data dir after shutdown.

What was verified (Linux only): the commands of "Done when" (fmt, clippy `-D warnings`, tests, bindings regenerated twice with identical output, `npm run typecheck`, `lint`, `test`); the api tests ran in a loop of dozens of runs. The lag test forces the overrun (broadcast capacity 1, a subscriber that reads nothing while 40 tasks run) and checks for the second `CaughtUp`; it needed a short drain after the last entry because `CaughtUp` follows the catch-up batches (a flake found and fixed during stress runs, as was a test snapshot taken before the hanging worker reached `running`). Not verified: macOS and Windows (`claude_found` with `PATHEXT`, the hostname fallbacks), `claude_found` through `PATH` for an arbitrary name beyond `git`, and a remote transport.

## Addendum 2026-11-07: implementation of step 9 (headless CLI)

`crates/orquestra-cli/src/` is wiring in `main.rs` plus `commands/{run,list,show,log,replay}.rs` and small helpers (`error.rs` exit codes, `data_dir.rs`, `session.rs`, `signals.rs`, `progress.rs`, `render.rs`, `entry.rs`, `format.rs`). The CLI uses only `orquestra_core::api` (and `adapter` for `replay`). Where the code differs from section 7 or the text was silent:

- **Runtime.** `main` is synchronous; `replay` runs as before (exit 1 for unparsed lines and for an unreadable file). The other commands build a multi-thread runtime and open the core with its handle. `list`, `show` and `log` also open the core (so they take the lock and run restart recovery, the intended "reopen" of the verification scenario) and shut it down before they print.
- **Exit codes.** 0 every worker succeeded (or the read command printed); 1 a worker ended in any state other than `succeeded` (failed, cancelled, interrupted); 2 invalid input (unreadable or invalid JSON file, `invalid_input` with field errors, repository not found, not git, bare, no commits, `dirty_tree_unconfirmed`, unknown id, `conflict`); 3 `OpenError::AlreadyRunning` ("in use by another Orquestra process"); 4 any other open failure (I/O, SQLite, migration, newer schema), `internal`, `git_unavailable`, `shutting_down`, write errors on stdout; 130 SIGINT or SIGTERM. Field errors print as `field: message` per line, a dirty tree lists up to 20 paths and says to use `--yes`. Everything except the stream in `--json` mode goes to stderr.
- **Input.** `run` deserializes `NewOrchestration` itself; `--yes` only ORs into `confirm_dirty`. A relative `repo_path` is relative to the current directory. `--claude-program` sets `CoreConfig::claude_program`; nothing else of the config is exposed.
- **Human output of `run`.** A two-line header (short id, goal, worker count, concurrency, base commit and ref, worktree root), then one line per worker state change `[slug] state (reason): message` and one line per change of a worker's last step `[slug] step: ...` (slug padded to the longest, so columns line up), then the summary: a table (worker, state, tokens `in X / out Y`, cost, changed files, denials), the failure of every worker that has one and its hints, a `Total:` line (counts, tokens, cache, cost) and `Worktrees:`. A cost is marked `(est.)` while it is not final (worker) or when `Totals.is_estimate` (total), and `(partial)` when `cost_partial`. Lines come from the entries of the subscription (`EntryScope::Orchestration`) for state changes, so the reason and message of the entry are shown, and from the worker rows for the last step; a state seen only in a row (after lag) is printed from the row; a redelivered entry prints nothing. The step shown last is printed just before a worker's final state line. Intermediate states can be skipped by the coalescing of the stream, never invented.
- **`--json`.** Each `StreamMessage` the subscription yields is printed as one JSON line (the subscription starts at the cursor `create_orchestration` returned, with entries of that orchestration), until every worker row is final; no summary.
- **Ctrl-C.** Handlers for SIGINT and SIGTERM are installed before the core opens, so an early signal is not lost. On a signal the loop ends, `shutdown()` runs (workers end `interrupted(app_closed)`), a note goes to stderr and the exit code is 130. No summary is printed (the handle is consumed by `shutdown`); `orquestra show` shows the result.
- **Short ids.** `show` accepts the full id or the 8-character short id; the short id is resolved with `list_orchestrations` and an exact `short_id` match (two matches would be an exit 2 asking for the full id). `log` takes a worker id in full (`show` lists them).
- **`log`.** Pages of 500; an entry or raw line flagged `truncated` is fetched whole with `get_log_entry` or `get_raw_line`, so no cut value is printed (a raw line the runner itself cut at its size guard stays as stored). Plain output is a header line `seq  time (UTC)  source/kind  summary` and long or multi-line text indented below it; `--raw` prints the raw stdout lines exactly as stored (byte for byte equal to a replayed fixture); `--json` prints one `LogEntryView` or `RawLineView` per line. `list --json` prints the `OrchestrationList`, `show --json` the `OrchestrationDetail`.
- **Data directory.** `--data-dir`, else a non-empty `ORQUESTRA_DATA_DIR`, else `dirs::data_local_dir()/dev.orquestra.desktop` (`dirs` 7.0.0, already in the lock file through Tauri). The directory is created by the core.
- **Core API additions.** `Display` for every text enum (`WorkerState`, `WorkerFailureReason`, `InterruptReason`, `OrchestrationPermissionMode`, `ChangedFileStatus`) and for `StateReason`, producing the wire text (generated by `text_enum!`), and `WorkerState::is_final` became `pub`. Test in `state.rs`. Ids already parse with `FromStr`, so nothing else was needed; no new exported types, so `src/bindings` is unchanged.
- **Dependencies.** CLI: `dirs`, `serde`, `thiserror`, `tokio` (`rt-multi-thread`, `macros`, `signal`); dev: `tempfile` and, on Unix, `nix` (SIGINT and liveness checks in tests). The spec's `uuid` was not needed.
- **Tests.** Unit tests in the CLI (exit codes, data directory choice, progress lines, entry text, formatting) and `tests/headless.rs` plus `tests/headless_signals.rs` (Unix) against the real binary, the fake agent, real temporary git repositories and data directories, with the core's `tests/support/` included by `#[path]`: a two-task run (exit 0, branches, worktrees under the data dir, HEAD, branch, index and `git status` unchanged, progress lines and summary), a failing task (exit 1, reason), a missing agent program (hint), invalid fields, malformed or missing file, non-git path, dirty tree with and without `--yes`, `--json` (every line a `StreamMessage`, all workers final at the end), `list`/`show` (full and short id)/`log` (plain, `--raw` equal to the fixture, `--json`), a 40 000 character stderr line and a 50 000 byte raw line printed whole, flag over environment over default (the environment is set on the child only), SIGKILL of a run followed by `show` (worker `interrupted`, entries intact and gapless, orphan agent gone), SIGINT and SIGTERM (exit 130, worker `interrupted`, agent gone), and a second command on a held data directory (exit 3, message).

What was verified (Linux only): fmt, clippy `-D warnings`, the tests (the whole suite three times, the CLI tests 15 more times, no flake), `pgrep -c orquestra-fake` is 0 afterwards, bindings regenerate with no diff. Not verified: macOS and Windows (the Windows signal path is `ctrl_c` only and untested), a real Claude Code run (step 10), and `$XDG_DATA_HOME`-less defaults on other systems than Linux (the Linux default is tested with a temporary `HOME`).

## Addendum 2026-11-07: review of step 9

- **Totals: tokens and cost flagged separately.** Running the CLI showed `cost $0.0019 (est.) (partial)` for a finished orchestration where one worker failed before any result: its tokens are unconfirmed, but its cost is simply absent, so the cost total is the exact sum of final costs and only a lower bound. `Totals.is_estimate` was split into `usage_is_estimate` (some worker that ran has token counts the provider did not confirm) and `cost_is_estimate` (some cost included in `cost_usd` is a live estimate); `cost_partial` is unchanged. The CLI now prints `tokens ... (est.)` and `cost $0.0019 (partial)` for that case. Tested through the public API (a finished worker plus one that fails without a result) and in the CLI's formatting tests; `src/bindings/Totals.ts` regenerated.

## Addendum 2026-11-07: implementation of step 10 (real-run check)

- **Headless scenario with real Claude Code passed** (Claude Code 2.1.319, `model: "haiku"`), exactly as the Verification section describes: three workers at concurrency 2 (the third started when the first ended), all succeeded in about 9 seconds for $0.0031 in total; the shell-written `shell.txt` showed up in the changed files with no stream event; `python3 -c` was denied and recorded live and in `permission_denials` while `node -e` ran; the user's repository stayed clean on `main`, with three `orquestra/<short id>/<slug>` branches and the worktrees under the data dir; `show` and `log` matched the run; SIGINT during a long worker gave exit 130 and `interrupted` after the restart with no `claude` process left in a worktree; `--claude-program /nonexistent/claude` failed every worker with `cli_not_found` and the install hint.
- **Open question 3 (prices) resolved.** `pricing::DEFAULT_PRICES` holds the current models from the official pricing page (read 2026-11-07): Claude Fable 5.1, Opus 5.5, Sonnet 5.5 and Haiku 5.5 (the lower Haiku tier, prompts up to 100,000 tokens). `cache_write` is the 1-hour cache write price, because Claude Code writes 1-hour entries. With these prices the estimate reproduces the provider's `total_cost_usd` of both recorded haiku runs to 1e-12 (tested).
- **Open question 4 (not logged in) resolved, and the hint fixed.** Recorded `not_logged_in.jsonl`: the CLI starts a session, then reports `authentication_failed` and exits 1. The old heuristic (log-in hint only without a session) missed this case. `AgentEvent::Error` gained `category` (`authentication`, `model_unavailable`, `other`; default `other`, additive), the Claude Code adapter maps the CLI's `error` code, `LiveState::session_usable()` is false after an authentication error, and `classify_exit` takes that instead of "session started". Tested in the adapter, live state and runner (`ErrorCategory.ts` generated, `AgentEvent.ts` regenerated).
- **CLI terminal output made safe** (security review of step 9): agent output, tool results and file names are untrusted, so every human-readable CLI line escapes control characters other than newline and tab, C1 controls and Unicode bidirectional overrides (shown as `\u{1b}`); JSON output is unchanged. Tested end to end with an escape sequence in a worker's stderr. Recorded as a constraint for the future TUI.
- **Test race fixed** in `api_run::repo_missing_is_computed_on_every_read` (step 8): under the full parallel suite the repository was sometimes deleted while the worker was still creating its worktree, which fails it as `worktree_failed`; the test now waits for `running` first.


## Addendum 2026-11-07: implementation of step 11 (Tauri transport)

- **Files.** `src-tauri/{Cargo.toml,build.rs,capabilities/default.json}`, `src/lib.rs` (setup, window and run events), `src/commands.rs` (the four commands, one-line bodies), `src/subscriptions.rs` (registry and `forward`), plus four small modules that keep `lib.rs` readable: `desktop.rs` (the managed `Desktop` state), `data_dir.rs`, `logging.rs`, `messages.rs` (dialog texts). The shell imports only `orquestra_core::api`. New workspace dependencies: `tauri-plugin-dialog` 2.8.4 (3.0 is alpha), `tracing-appender` 0.2.5, `tracing-subscriber` 0.3.23 (`std`, `fmt`, `env-filter` only). Tauri features unchanged (defaults).
- **Open question 15 (capability identifiers) answered.** `AppManifest::commands(&["api_call", ...])` generates, per command, `allow-<name>` and `deny-<name>` with underscores turned into dashes and no prefix: `allow-api-call`, `allow-api-subscribe`, `allow-api-unsubscribe`, `allow-pick-directory` (seen in `gen/schemas/acl-manifests.json` under `__app-acl__`, and in `permissions/autogenerated/<command>.toml`). The assumption of the spec was right. With the manifest in place a command without its `allow-` entry is refused. Verified in the real webview: `invoke("plugin:dialog|open")` fails with "dialog.open not allowed", so the frontend has no dialog access, and the four commands work. `build.rs` writes `src-tauri/permissions/autogenerated/` on every build; it is git-ignored like `gen/schemas/`.
- **Open question 16 (`Channel::send` after a reload) answered.** It does not fail. A channel is a JS callback id; `send` evals a call to it in the webview, which still exists after a reload, so it returns `Ok` and the page logs `[TAURI] Couldn't find callback id`. (Read in `tauri/src/ipc/channel.rs` and observed: after a reload the forwarder logged `ok=true` for the messages it sent to the dead channel.) `send` errors only when the webview or window is gone, and for large payloads on an unregistered webview it silently drops them and returns `Ok`. So the forwarding task cannot rely on `send` failing; the real mechanisms are the per-window replacement (the reloaded page subscribes again from its cursor, which ends the old task) and `WindowEvent::Destroyed`, which removes the window's subscription. `send` failing still ends the task (the webview was torn down).
- **Data directory.** `ORQUESTRA_DATA_DIR` (non-empty) else `app.path().app_local_data_dir()`. Tauri computes it as `dirs::data_local_dir()/<identifier>` and the identifier is `dev.orquestra.desktop`, so it is the same folder the CLI falls back to (the headless run of the in-use check and `orquestra list --data-dir` on the app's folder used the same files). The value is passed into a pure function; tests never set the environment.
- **Core state and shutdown.** `Desktop { core: RwLock<Option<Orquestra>>, subscriptions }`. `Orquestra::shutdown` consumes the handle, so the core sits in an `Option` behind a tokio `RwLock`: commands take a read guard, shutdown takes the write guard (waiting for calls in flight) and `take()`s it, which makes shutdown run exactly once whoever calls it. After it, and when the core never opened, every command answers `shutting_down` instead of panicking on missing state. Tauri's async runtime is `tokio::runtime::Runtime::new()`, a multi-thread runtime, and its handle is what the core gets.
- **Open failure.** The window is hidden, the error is shown in a native dialog from Rust (non-blocking `show` with a callback, since setup runs before the event loop), and the callback exits with code 1. Texts are in `messages.rs`: "Another Orquestra, the desktop app or the orquestra command line, is already using this data folder: ... Close it ..." for `AlreadyRunning`, an update hint for `SchemaTooNew`, otherwise the reason plus the log folder. Exit code 1 for every open failure (the CLI's finer table does not apply to a GUI).
- **Closing.** The window's close and a quit requested elsewhere (`ExitRequested` without a code, for example Cmd+Q) are always held back first, because counting workers is a database read that must not block the main thread. A task then counts queued, starting and running workers over `list_orchestrations`: none (or no core) quits at once; otherwise a native confirmation says "2 workers are running. Quit and stop them?" with the buttons "Quit and stop" (default) and "Keep open". Confirm shuts the core down (workers end `interrupted`) and calls `app.exit(0)`; cancel keeps the window. A second request while the dialog is open is ignored. If the count cannot be read, the prompt says so and asks anyway. `RunEvent::Exit` calls the same shutdown with `block_on` as the last chance. Phase 1 has one window, so closing it is quitting; revisit when a second window exists.
- **Subscriptions.** One per window label; `start` spawns the forwarder while holding the registry lock so its own cleanup cannot run before its entry exists, and aborts the replaced task, which drops its core `Subscription` (that aborts the core's feed task). `forward` is generic over a small `Source` trait (implemented for the core's `Subscription`, and for a stand-in in tests). `api_unsubscribe` is idempotent. The catch-up messages can reach the channel before `api_subscribe` returns its id; the frontend bridge must not depend on the order.
- **Logging.** `<data>/logs/orquestra.<date>.log` (the appender puts the date between prefix and suffix, so it is not literally `orquestra.log`), daily rotation, 7 files kept, `info` unless `ORQUESTRA_LOG` holds a valid filter. The directory is created `0700` before the core opens (so errors while opening are logged too). If logging cannot start, the app runs and says so on stderr.
- **`pick_directory`** uses the non-blocking `pick_folder` callback bridged with a oneshot, not a blocking pick on a thread. It has no parent window (the signature of the spec takes only `app`).
- **Verified (Xvfb, debug build, Vite dev server).** Empty data dir: the window shows today's empty state (`/tmp/.../scratchpad/smoke1.png`), the dir has `orquestra.sqlite3`, the lock and `logs/orquestra.<date>.log`, mode 0700; closing the window (a `WM_DELETE_WINDOW` message sent with a small ctypes X11 script, there is no window manager) closed without a dialog and `orquestra list --data-dir` then succeeded (lock released). In use: with `orquestra run` (fake agent, two hanging workers) holding the dir, the app showed the error dialog (`inuse.png`) instead of crashing and exited 1 after the dialog was dismissed with a synthesized Return key; stopping the run left no fake agent process. Real webview calls (a temporary probe in `src/main.tsx`, removed): `app_info`, `list_orchestrations`, `create_orchestration` (two hanging workers, `claude` on PATH being the fake agent), `api_subscribe` (caught_up and batches arrived through the channel), a typed `not_found` error, `api_unsubscribe` twice, and the denied dialog plugin. With the two workers running, closing showed "2 workers are running. Quit and stop them?" (`quit-prompt.png`); Escape kept the window, closing again and confirming exited 0 and the CLI showed both workers `interrupted`. The reload check of question 16 used the same probe.
- **Not verified.** The folder picker (no way to drive a native file chooser here), Windows and macOS (including the Cmd+Q path), SIGTERM/SIGINT of the desktop process (not handled: the process dies without shutting the core down, the lock is released by the OS and the next start recovers the workers as `interrupted`), and the final frontend bridge (step 12 exercises the commands through `bridge.ts`).

## Addendum 2026-11-07: implementation of step 12 (frontend bridge and store)

- **Files.** `src/lib/{transport.ts,bridge.ts,appState.ts,appStore.ts,validation.ts,format.ts}`, `src/hooks/{useAppStore.ts,AppStoreProvider.tsx,appStoreContext.ts}`, `src/test/{fakeTransport.ts,fixtures.ts}`, `eslint.config.js`, `App.tsx` (provider only). `@tanstack/react-virtual` 3.14.26 installed with `--save-exact` (still current); the worker panel of step 16 uses it, nothing imports it yet.
- **`transport.ts` (new, not in the step's file list).** `Transport`, `ApiCallError`, `toApiCallError` and the type helpers live in a module with no Tauri import; `bridge.ts` implements `tauriTransport` and re-exports them. Reason: the store, the fake and a future WebSocket transport must not pull `@tauri-apps/api` in through `bridge.ts` (section 12). The ESLint rule (`no-restricted-imports`, pattern `@tauri-apps/*`) exempts only `src/lib/bridge.ts` and its test.
- **`subscribe` gained an optional third argument `onEnd(error | null)`.** The channel of Tauri gives no signal when the core side ends a subscription, so "reconnect when the subscription ends" needs the transport to say so; `tauriTransport` never calls it (nothing ends a subscription on the Rust side except shutdown, which kills the app). In the desktop the reconnect path therefore runs when `list_orchestrations` or `api_subscribe` fail (for example `shutting_down`); the `onEnd` path is exercised with the fake and is what a remote transport will use.
- **Early channel messages.** The `Channel` handler is set in its constructor, before `api_subscribe` is invoked, and forwards at once without waiting for the id. The store tags every subscription with a generation: messages of an older generation are dropped, and a subscribe call that settles after it was replaced or the store was stopped unsubscribes itself at once. The unsubscribe function is memoized (idempotent), never rejects and silences the channel. It cannot be called before `subscribe` resolves because it is the resolved value; the store's generation check covers that window.
- **State semantics.** The cursor is moved only by the list (bootstrap), batches and `caught_up`, never by a detail snapshot: a detail covers one orchestration, and taking its cursor would skip changes of the others. Rows replace stored ones when `last_event_id` is newer; for summaries when not older, because `repo_missing` is read on every call and an equal id can carry a fresher value. Logs exist only for opened workers; entries of other workers are ignored, and an open log is paged with `get_worker_log` (limit 1000, from `lastSeq`). A gap, a `caught_up` (every reconnect and focus change) and a request made while a load runs each cause one more round of the same loop, so the page fetched before the subscription started and the stream cannot leave a hole. `complete` means the history was paged to its end; `loading` that a request is in flight. Logs are dropped when another orchestration takes focus. Connection stays `live` across a focus change (only a reconnect shows `catching_up`), so the banner does not flicker. Backoff 1 s doubling to 30 s, reset by `caught_up`. Messages are applied once per animation frame, with a 250 ms timer as a fallback because a hidden WebView gets no frames.
- **`app_info`** is loaded after the list (failure ignored, retried on reconnect) into `state.appInfo`; `validation.ts` takes `Limits` as a parameter and falls back to `DEFAULT_LIMITS` (the values of 5.2) until it is there.
- **Format deviations.** USD uses 4 decimals under $1 as the spec says, and 2 from $1 (the CLI always prints 4). Durations are the CLI's, extended with hours (`1h 02m 05s`; the CLI would print `62m 05s`). Timestamps are local time (the CLI prints UTC). Short SHA is 7 characters.
- **Not built.** Pass-throughs for `get_log_entry`, `get_raw_lines` and `get_raw_line` (steps 16 add them where used); `useNow`.
- **Tests (68 in the frontend suite after this step).** applyBatch (both arrival orders, stale and equal rows, summaries, duplicate and old entries, gap, page merge), store (bootstrap order, early messages, list failure and backoff, reconnect from the cursor with growing delays, stop, one notification per frame, focus change from the store cursor, not_found, worker log paging, gap refetch, log drop, actions and typed errors), hook (no re-render on unrelated change), validation (every rule of 5.4, paths, several errors, custom limits), format, bridge (mocked `@tauri-apps/api/core`: command names and payloads, channel wiring, early messages, idempotent unsubscribe, ApiError mapping), and the lint restriction through ESLint's Node API (a file importing `@tauri-apps` fails outside `bridge.ts`).
- **Verified end to end (Linux, Xvfb, debug build, Vite dev server).** A data dir holding an orchestration created with the CLI and the fake agent (two `bash_tool.jsonl` replays). A temporary probe in `src/main.tsx` (removed) ran the real `tauriTransport` and store inside the webview and rendered the state: the list arrived (the CLI orchestration, `finished`), the connection went `catching_up` then `live`, the probe created a second orchestration through the store (three slow fake workers, concurrency 2), and live batches through the real Channel moved the worker rows and summary from `running` to `finished` (cursor 70, 32 notifications for the whole run); opening the orchestration loaded its detail, resubscribed with scope `orchestration` and paged the first worker's log (14 entries, `complete`). No fake agent process was left (`pgrep -c orquestra-fake` is 0). Not verified in the real app: reconnect after a lost subscription (no signal exists there), a reload of the page with an active subscription, `pick_directory` and `cancel_worker`, other platforms.

## Addendum 2026-11-07: implementation of steps 13 and 14 (shell, list, new orchestration)

- **Files.** `src/App.tsx` (providers and the view switch), `pages/{AppShell,HomePage,OrchestrationPage,NewOrchestrationPage}.tsx`, `components/shell/ConnectionBanner.tsx`, `components/orchestrations/{OrchestrationList,OrchestrationRow,OrchestrationStateBadge}.tsx`, `components/new-orchestration/{RepositoryField,SubtaskEditor,AllowlistEditor,DirtyTreeDialog,messages}`, `hooks/useRepositoryPreflight.ts`, `lib/newOrchestrationForm.ts` (reducer, request builder), `ui/{Button,Badge,StateBadge,Field,TextField,TextArea,Dialog,Toast,Skeleton,Spinner,icons,cx}`, `test/render.tsx`. `lib/format.ts` gained `workerCountParts`.
- **Tokens added** (both files): `--size-row-indicator` (3px, selected row bar), `--measure-form` (720px), `--duration-loop` (1000ms, spinner and `starting` arc; zeroed under reduced motion). Skeletons are static blocks (no shimmer, so no token).
- **Orchestration view is a stand-in.** `OrchestrationPage` shows goal, state, base commit, totals and a plain worker list with state badges, plus loading, not-found and error; step 15 replaces it.
- **Decisions.** The dialog is hand-written (portal, focus trap, Escape, backdrop, `inert` on the other body children, focus restored), not native `<dialog>`: same behavior in every WebView and testable in jsdom. Start is enabled when client validation passes and the preflight of the current path succeeded. A dirty preflight opens the dirty dialog before any create call; a `dirty_tree_unconfirmed` from the core (tree changed meanwhile) opens it too, using the core's paths. Enter in a field never submits (Start spends money). Errors show once a field was left or holds a wrong value (empty-required errors wait for the blur); the core's field errors show next to inputs and clear when their field changes. Reorder: buttons, Alt+Up/Down in any control of a subtask, focus kept and a live-region announcement. Copy rule from the coordinator: all copy sits in components as whole strings (`components/new-orchestration/messages.ts` holds the error wording; the core's English validation messages are appended after the field name, the one place text is composed from a backend string).
- **Verified.** Vitest (124 tests): list, banner, shell flow, form, dialog, toast, reducer, wording. Real WebView (Xvfb, light and dark), screenshots in `/tmp/claude-1000/-home-void-workspace-orch-ai/fd0effba-e3ad-4f56-bc32-f5c3c2ecdc14/scratchpad/vis`: `empty-{light,dark}.png`, `list-light-open.png`, `flow-{light,dark}-{1-list,2-form-empty,3-preflight,4-error,5-dialog,6-created,7-after}.png`. An orchestration created from the form with two fake-agent workers ran to the end. A bug found there: the dialog marked itself `inert` (jsdom does not enforce it); fixed and covered by a test.
- **Not verified.** The native folder picker (Browse), a narrow window (960px minimum by CSS reasoning only), the connection banner and list error in the real app (Vitest only), `prefers-reduced-motion`.

## Addendum 2026-11-07: implementation of steps 15 and 16 (board and worker panel)

- **Files.** `pages/OrchestrationPage.tsx` (replaces the stand-in), `components/board/{OrchestrationHeader,Board,WorkerCard,messages}`, `components/worker/{WorkerPanel,EventStream,EventRow,RawLines,ChangedFiles,DenialsList,FullEntryDialog,VirtualLog,PanelState,WorkerNumbers,entryDisplay,eventRows,messages}`, `ui/{Tabs,Notice,CopyButton}`, `ui/Dialog` (a `size="wide"` variant), `lib/{board,clock,clipboard}.ts`, `hooks/useNow.ts`, `test/{layout,workerPanel}`, and the store additions below. `Tabs`, `Notice` and `CopyButton` are new primitives (the design system already named `Tabs`; the other two are used by both the panel and the dialog).
- **Store additions** (the store stays the only place that talks to the `Transport`). `rawLines: Map<workerId, { lines, lastLineSeq, complete, loading, error }>` with `loadRawLines(workerId)`: raw lines are paged on demand, one page of 1000 per call, by the Raw tab and by its list when the view comes within 20 rows of the last line held (the events tab is different: step 12 already pages the whole log in a loop, and the list is virtualized over it). They are not streamed, so the store asks again for the open worker when its log grew or its row changed in a flushed batch, and drops them when another worker or orchestration opens. `getFullEntry(workerId, seq)` and `getFullRawLine(workerId, lineSeq)` are pass-throughs for `get_log_entry` and `get_raw_line` (nothing is kept: the dialog holds what it fetched). `reloadOrchestration(id)` and `reloadWorkerLog(workerId)` serve the Retry buttons. `store.clock` is one shared clock (`lib/clock.ts`): `subscribe` starts a single `setInterval` (1 s, `clockIntervalMs` in the store options) and the last unsubscribe stops it; `hooks/useNow.ts` reads it with `useSyncExternalStore`. Only the small `Elapsed` component of a card or panel whose worker is `starting` or `running` calls it, so a board with nothing active mounted runs no timer, and a tick re-renders those components only. Selectors: `selectBoardColumns` (workers of one orchestration in task order, grouped by `lib/board.ts`) with `boardColumnsEqual` so the page re-renders only when a worker changed; cards are `memo`.
- **Orchestration view.** Header: goal (two lines, then "Show full goal"), state, base commit (`0123456 on main`, full hash in the tooltip, bare hash for a detached HEAD), repository path (ellipsis, full path in the tooltip), tokens and cost with `(est.)` and `(partial)` from `format.ts`, the allowlist read-only (chips, or a sentence when empty), the bypass warning and the repository-missing notice. Board: five columns in a grid of `minmax(--size-column, 1fr)` (they share a wide window, scroll horizontally in a narrow one, and scroll their cards vertically on their own), cards in task order, a skeleton while the workers load, an error with Retry when only the workers fail, and the page-level loading, not-found and error states. A card is a toggle button (`aria-pressed`), named `title, State`, described by its numbers, last step and flags; a second click closes the panel. Escape anywhere in the view closes it and focus goes back to the card.
- **Worker panel.** An `aside` labelled by the worker's title; focus moves to the title when it opens (the panel is keyed by worker, so choosing another card moves it again). Docked beside the board from 1360 px; below that it overlays the board over the full height of the view, header included, because at 960 x 600 the header and the panel's summary leave no room for events otherwise. Summary: state, provider, model, bypass badge, elapsed time, tokens and cost, failure in words with the core's message (or the exit code when there is none), hints, worktree and branch with copy buttons, denials (rule 20), Cancel. Tabs follow the ARIA pattern (`ui/Tabs`). Events: every kind of entry is rendered (`entryDisplay.ts`), a result is folded under the command or tool call it answers, content over 8 lines or 480 characters is collapsed with "Show full", which opens `FullEntryDialog` (it fetches the entry first when the core cut it at 16 KiB, otherwise shows what the list holds). Raw: line number, byte length, "Invalid UTF-8" badge, preview of 3 lines or 200 characters, "Show full" through `get_raw_line` (with a note when the stored line itself was cut). Both lists use `VirtualLog` (`@tanstack/react-virtual`, overscan 10, `measureElement`): follow the tail while at the bottom, stop when the user scrolls up (a decrease of `scrollTop`; content growth never changes it), "Jump to latest", and a `ResizeObserver` keeps the end in view when the panel's summary grows. Changed files: status letter and word, folder-first middle truncation, count in the tab, "Available when the worker ends." before.
- **Decisions.** Cancel asks for confirmation (the DESIGN_SYSTEM rule for effects that cannot be undone; a worker cannot be resumed in phase 1, and the button sits next to the close button). Safe action first and focused ("Keep it"). After the call the panel says "Cancelling..." until the row arrives with `cancelled`; `conflict` is a quiet toast ("already ended"), anything else an error toast with the core's reason. Copy buttons try `navigator.clipboard.writeText` and fall back to a selected textarea with `execCommand("copy")` (`lib/clipboard.ts`); the button turns into a check and a polite live region says it. The last step on a card is one line (the task); `DESIGN_SYSTEM.md` said two and now says one. Estimates: tokens and cost show `(est.)` until `usage_final` / `cost_final` (rule 13); a worker that never reported anything says "No usage reported" instead of dashes; a queued one says it waits for a free slot. The `usage` entries are rendered as quiet one-line rows (they are noise but they are real entries). `useNow()` takes no interval: the interval is the store's, so there is one clock.
- **Tokens and docs.** One token added to both files: `--measure-dialog-wide` (880px). `DESIGN_SYSTEM.md` also documents the board grid, the overlay height, the card and log row conventions as built, the dialog size, `Notice` and `CopyButton`, and `src/CLAUDE.md` the test helpers and the clock.
- **Tests (265 in the frontend suite after this step, 141 new).** Store: raw lines (on demand, refresh when the log grows, error, dropped on another worker), full entry and raw line pass-throughs, board selectors, reloads, clock. Libs: `board`, `clock`, `clipboard`, `format` additions. Components: `WorkerCard` (every rule 12 field, estimates, denials with plural, bypass, failure reason, interrupted, queued, ticking only for active workers, no timer when only finished ones are shown), `Board`, `OrchestrationHeader`, `entryDisplay` (every kind), `eventRows`, `EventStream` (kinds, collapse, Show full with and without a fetch, retry, Escape and focus return, virtualized window, tail following, scroll up, Jump to latest, loading, empty, error), `RawLines` (Show full, invalid UTF-8, paging, live refresh, states), `ChangedFiles`, `DenialsList`, `WorkerPanel` (header, failure, hints, copy, Cancel only while active and through the store, tabs and keyboard), `Tabs`, `CopyButton`, `OrchestrationPage` (states, panel open, switch, Escape and the close button return focus, Escape inside a dialog keeps the panel).
- **Verified in the real WebView** (Xvfb, debug build, Vite dev server; light and dark; the window resized with `XResizeWindow` to 1440x900 and to 960x600, because without a window manager it keeps its 1280x800 default, below the 1360 px docking breakpoint). Orchestrations were created through the real form (briefs pasted from the X clipboard) with fake-agent scenarios: a mixed run (slow replay, a hang, exit code 3, a denied command, a 40 000 character stderr line plus a 40 000 byte stdout line and files written in the worktree, a not-logged-in replay), eight workers at concurrency 8, a queue with two hangs and a waiting worker, and a slow one for live following. Seen: workers in several columns while running, the board under load (8 running cards updating, no visible lag), card close-up, live events following the tail, scrolling up and "Jump to latest", "Show full" for the 40 000 character stderr line (fetched through `get_log_entry`), the Raw tab, Changed files with a long path truncated in the middle, a failed worker with reason and hint, a denial (card badge, panel list, event row), Cancel from the panel (confirmation, then the cancelled state; the queued worker then started), Escape returning focus to the card, and the 960 px overlay. Screenshots: `/tmp/claude-1000/-home-void-workspace-orch-ai/fd0effba-e3ad-4f56-bc32-f5c3c2ecdc14/scratchpad/vis2/final/{L,D}-*.png`. Clipboard: `navigator.clipboard.writeText` works in the dev origin (`http://localhost:1420`, a secure context) and the textarea fallback also works (forced and checked with `xclip -o`: both put the path on the X clipboard).
- **Found by looking, fixed.** The header was too tall at 960x600 (three-line goal, facts wrapping): goal clamped to two lines with a toggle, allowlist label and content on one line, the repository path takes what the other facts leave. The overlay panel left no room for events under the header: it now covers the full height. `display: contents` on the worktree rows broke the grid in WebKitGTK: plain grids per row. Tab names read "Changed files3": a space in the accessible name. The raw and event previews showed too many lines for a 40 000 character line: 480 and 200 character limits, ending in "...". The `Show full` copy button in the dialog was a 24 px icon beside a 32 px button: a labelled button variant.
- **Fixed in review.** At 1440x900 the board showed only four columns (five at 272 px need a 1720 px window), so Stopped sat off screen: `--size-card-min` went from 240 to 184 px and `--size-column` from 272 to 208 px, and all five now fit from a 1440 px window without the panel (with the panel docked the board still scrolls horizontally, by design). The main area also scrolled vertically by a few pixels: the visually hidden labels of cards below the fold are absolutely positioned, and their containing block was the page, outside the column's scroll area, so they stretched the page. The board's card list, the panel summary and the changed files list are now `position: relative`. Both checked in the real WebView at 1440x900 (all five columns, no page scroll, docked panel).
- **Not verified.** The production origin (`tauri://localhost`) for the async clipboard API (the fallback does not depend on it); other platforms; `prefers-reduced-motion`; a keyboard-only pass in the real WebView (Tab, Enter, Escape, tab arrows are covered by Vitest); the board with more than eight workers or a log of tens of thousands of entries (the events tab pages the whole log in a loop, as step 12 built it); a window narrower than 960 px.

## Addendum 2026-11-08: step 17 manual desktop scenario

Run in the real desktop app (Xvfb 1440x900, debug build, Vite dev server) with real Claude Code 2.1.319 (`claude-haiku-5-5`) on a throwaway repository, then with the fake agent where noted. Screenshots, scripts, data dir and repository: `/tmp/claude-1000/-home-void-workspace-orch-ai/fd0effba-e3ad-4f56-bc32-f5c3c2ecdc14/scratchpad/e2e/` (`f*` light, `d*` dark). Real spend from the app: about $0.0117 across 14 real workers (the fifth orchestration, bypass, used the fake agent and shows $0.0030 of fixture cost).

1. **Empty state: passed** (`s1-empty.png`).
2. **New orchestration: passed.** Browse opens the native GTK file chooser under Xvfb (`f1-browse.png`) and Cancel returns to the form; choosing a folder in it was not driven (keystrokes do not reach the portal window), so the path was typed. Non-git folder: error, Start disabled (`f2-nogit.png`). Dirty repository: warning in the form (`f2-dirty.png`) and the confirmation dialog on Start (`f2-dirty-dialog.png`). Empty goal and duplicate title: Start disabled with the reason in the footer (`f0.png`, `f2-dup.png`).
3. **Four subtasks at concurrency 2: passed** (`f3-run-1.png` queued and running, `f3-run-2.png`, `f3-run-6.png` done). All four succeeded in under 10 s; estimates show "(est.)" while running. Header tokens (in 18 / out 1,205) and cost ($0.0068) equal the sums of the cards ($0.0010, $0.0010, $0.0006, $0.0041 are rounded displays of 0.001049, 0.000984, 0.00064, 0.004102).
4. **Open a running worker: passed.** A slow real task (six `sleep 5` calls) streamed entries as they arrived and followed the tail (`f4-live-1.png`, `f4-live-3.png`). Raw tab (`f4-raw.png`), "Show full" on the 30 KB `big.txt` read and its dialog (`f4-showfull.png`), Changed files for the Write worker and the shell-redirect worker (`f4-files-write.png`, `f4-files-shell.png`).
5. **Cancel: passed (real Claude).** Queued worker cancelled from its panel never started (`f5-q-cancelled-board.png`); a running one reached cancelled about 1 s after confirming (`f5-run-cancel-1.png`, events show Cancel requested, exit code 143, cancelled in the same second).
6. **Denial: passed.** Card badge "1 denial" and the command `python3 -c "print(42)"` in the panel (`f6-denial-panel.png`).
7. **Quit with running workers: passed, adapted.** The confirmation says "2 workers are running. Quit and stop them?": it gives the count, not the names (the design of step 11, open question 9). "Keep open" kept the app and the workers (`f7-quit-dialog.png`, `f7-keep-open.png`); "Quit and stop" quit and left no `claude --print` process. After restart on the same data dir both workers are Interrupted with their earlier events (`f7-restart.png`, `f7-restart-panel.png`). Real Claude workers were used (about $0.002).
8. **Bypass: passed** with the fake-agent shim (never real Claude): warning on the orchestration and on every card, and in the panel (`f8-board.png`, `f8-panel-bypass.png`).
9. **Both themes: passed.** Items 3 to 8 re-checked in dark (`d3-board-finished.png`, `d4-running-panel.png`, `d5-*.png`, `d6-denial.png`, `d4-showfull.png`, `d8-bypass.png`). The eight-worker load test was not repeated: nothing changed that affects it.

**Fixed (frontend).**
- A worker cancelled while queued showed a worktree path and branch that were never created, next to a dialog saying "Nothing is created for it", and "- No usage reported". The panel now hides worktree and branch for queued and never-started workers, and the card and panel say "Cancelled before it started." (`lib/board.ts` `neverStarted`, `WorkerNumbers`, `WorkerPanel`; tests in `WorkerPanel.test.tsx`, `WorkerCard.test.tsx`).
- With the Bypass badge the panel's Cancel button wrapped onto its own row. Cancel now sits in the title row beside the close button.

**Evaluated, not fixed.** The "not signed in" hint is not tied to exit code 3: the core adds it to any failed worker (nonzero exit, no result or error result) whose session never started. No real run hit it wrongly: a bad model name (`not-a-real-model`) fails with a started session and shows no hint (`e-badmodel.png`). A crash before the init event for another reason (corrupt CLI config, unwritable home) would still say "not signed in".

## Addendum 2026-11-08: step 17 review fixes and verification

- **Workers survived a signal to the desktop app (fixed, `src-tauri/`).** Reproduced end to end: the app on a second Xvfb display with two fake-agent workers hanging, then `kill -TERM` to the app: the app died and both workers kept running, because the process ended without `RunEvent::Exit` and the workers sit in their own process groups. Six such leftovers from the step 15-16 visual rounds were found still running (through the `claude` symlink their command line is `claude --print ...`, so `pgrep -f orquestra-fake-agent` had missed them). The shell now watches SIGTERM, SIGINT and SIGHUP (`watch_signals` in `src-tauri/src/lib.rs`, tokio `signal` feature in `src-tauri/Cargo.toml`, no new crate): it runs the same shutdown as a confirmed quit, without the dialog, and exits with 128 plus the signal number; a second signal during the shutdown exits at once. Re-run with SIGTERM and with SIGINT: no worker left, both workers `interrupted`, the log shows `signal received: stopping the workers`. Ctrl-C under `npm run tauri dev` (SIGINT to the whole process group, as a terminal sends it) also checked: the app logs the signal and starts the shutdown, the Tauri CLI ends it before the shutdown finishes, yet no worker is left (they were already terminated) and both show `interrupted`. Not covered: SIGKILL (cannot be caught; the next start's recovery stops leftovers on Linux, documented in the README).
- **Failure detail (core, `state.rs`).** A nonzero exit with an error result now carries the agent's own error text as the worker's message (for example "There's an issue with the selected model (not-a-real-model)...") instead of "the agent exited with code 1"; the code stays when there is no usable error text, and in the log. Checked with a real run with a bad model name: the panel's failure notice and the State row show the reason. Unit tests in `state.rs`.
- **Log-in hint wording (frontend).** The hint fires whenever no session started, which is a guess, not a fact (a crash before the init line gets it too). The copy now says so: "Claude Code stopped before its session started, which usually means it is not signed in. ... If it is signed in, the stderr lines in Events say what went wrong."
- **State row (frontend).** "Now failed. The process exited with an error." is the headline; the core's detail goes on its own line below instead of in parentheses, which read badly with multi-sentence errors and assembled a sentence from fragments.
- **Card numbers (frontend).** In a narrow column the card's numbers wrapped differently as counts grew, so the card changed height while running. The card now uses two fixed lines (elapsed and cost, then tokens); the panel keeps one line.
- **Interrupted while queued (frontend).** The step 17 fix for workers cancelled while queued also applies to workers the app's closing interrupted while queued (open question 8): no worktree or branch rows, and one note, "The app closed before this worker started.", instead of "... before this worker finished.". `started_at` is set once the process runs, so a worker stopped in the instant between `starting` and its process starting looks the same; its worktree, if one was made, is empty.
- **Quit dialog wording.** It gives the number of running workers ("2 workers are running. Quit and stop them?"), as open question 9 decided; the manual scenario's "names the running workers" means that count.
- **Headless scenario re-run with real Claude Code** (haiku, $0.0031): three workers at concurrency 2, the denial recorded and the worker still succeeded, the shell-written file in changed files, repository clean on `main`, three `orquestra/*` branches, `show` and `log --raw` consistent, Ctrl-C exits 130 with both workers `interrupted`, `--claude-program /nonexistent` gives `cli_not_found` with the install hint.
- **Found, logged:** `orquestra show ... | head` prints a broken pipe error and exits 4 (`docs/backlog/bugs/2026-11-08-cli-broken-pipe-error.md`).
- **Commands:** the full Verification block passes (fmt, clippy on the core crates and the desktop shell with `-D warnings`, every Rust test, bindings regenerated into a temporary directory and identical to `src/bindings/`, frontend lint, typecheck, tests and build).
