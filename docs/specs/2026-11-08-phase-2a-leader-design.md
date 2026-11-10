# Phase 2a - Leader with Claude Code: technical design

- **Date:** 2026-11-08
- **Status:** Implemented (2026-11-10)
- **Related plan:** [`docs/plans/2026-11-08-phase-2a-leader-plan.md`](../plans/2026-11-08-phase-2a-leader-plan.md)

## Summary

Phase 2a adds orchestrations **with a leader**: a long-lived Claude Code session that plans, coordinates and reviews through Briareu's MCP tools, next to the unchanged phase 1 manual mode. The core gains an MCP server, a per-orchestration actor (the conductor) that owns plans, dependencies, questions, merges, checks and reviews, and an orchestration branch with its own worktree.

| Layer | Path | Change |
| --- | --- | --- |
| Core | `crates/briareu-core/` | New `mcp/` (Streamable HTTP MCP server on 127.0.0.1 with `rmcp`, one bearer token per agent run, role-based tools, progress heartbeats) and `orchestrator/leader/` (conductor actor: plan versions and validation, dependency-aware dispatch, leader inbox, questions, accept and merge, checks, review, cleanup, merge into the user's branch, restart and resume). Migration `0002_leader.sql`. Generic `WriteMsg::Apply` change sets in the writer. Runner: multi-turn stdin, MCP config files, worker base commit, leftover commit. Adapter: roles, multi-turn input, MCP attachment, session totals. `git.rs`: branches, merges, cleanup. API: 12 new methods, new views, scoped detail rows in the stream. |
| Test support | `crates/briareu-fake-agent/` | Multi-turn stream-json stdin, scenario taken from a fenced block, scripted steps, an MCP client over HTTP (progress aware), resume state, input echo. |
| Headless CLI | `crates/briareu-cli/` | `briareu lead` and `briareu resume` (interactive, or JSON lines in and out), `show` and `log` extended for plans, questions, checks and summaries. |
| Desktop shell | `src-tauri/` | Quit confirmation also counts a running leader. Nothing else: every new call goes through `api_call`. |
| Frontend | `src/` | Mode choice and leader form, orchestration view with **Needs you**, plan review editor with replan diff, questions, final summary and merge, message box, leader panel, board by subtask, live SVG graph with a hand-written layered layout. |

## Background

This spec implements the approved plan: business rules 1 to 40 plus 28a, its edge cases and its screens. Decisions it builds on:

- **`OPEN_QUESTIONS.md`, Resolved:** phase 2a product decisions (2026-11-08); the leader is a CLI through the same adapters, connected to Briareu's MCP server, never a direct model API call (2026-11-08); every interface reaches the core only through its API, and the core becomes a service in phase 2.5 (2026-11-07).
- **`OPEN_QUESTIONS.md`, Open, "How does the leader's MCP server reach the running app?":** decided here (section 4): a Streamable HTTP endpoint **inside the core** (not `src-tauri`), bound to 127.0.0.1 on an OS-chosen port, one bearer token per agent run, passed through a generated `--mcp-config` file. The phase 2.5 service hosts it unchanged.
- **`CONSTRAINTS.md`:** core without Tauri; agents only through adapters with the isolation flags; the leader acts only through Briareu's MCP tools; raw lines stored before parsing; loopback only; no network dependency; ts-rs bindings.
- **Verified CLI facts** (`docs/concepts/agent-cli-contracts.md`, section "Briareu's MCP tools, long waits and resumed sessions", Claude Code 2.1.319): HTTP MCP config with an `Authorization` header works under `--strict-mcp-config`; MCP tools survive `--tools=Read,Glob,Grep`; they need `--allowedTools=mcp__<server>`; the `tool_use` line streams before the call returns; `tools/call` carries `_meta.progressToken` and `_meta["claudecode/toolUseId"]`; an SSE call that sends `notifications/progress` every 15 s survived a 400 s wait with no configuration; `--resume` keeps context; `total_cost_usd` and `modelUsage` are session-cumulative across resumes while `usage` is per run; `--input-format=stream-json` gives several turns in one process and a message written mid-turn is folded into the running turn.

Existing code it builds on (phase 1, see the phase 1 spec and its addenda): the store with one writer thread and `last_event_id` on every row change (`store/`), the runner (`runner.rs`: process group, raw lines first, stop reasons, `classify_exit`), live usage (`live.rs`), the orchestrator with its claim on queued workers (`orchestrator/`), the API with catch-up subscriptions (`api/`), `git.rs` over the git CLI, the fake agent, the CLI over the API, and the frontend store fed by snapshots plus the stream.

What the code forces:

- `events.worker_id` is `NOT NULL REFERENCES workers`, and `events.source` has a `CHECK` limited to `agent` and `runner`. Leader activity and orchestration-level records therefore need a `workers` row for the leader, and a third source needs the `events` table rebuilt (section 3).
- `workers.task_id` is `NOT NULL` with `UNIQUE (task_id)`: the leader has no task and reruns create several workers per task, so `workers` is rebuilt (the phase 1 spec already planned to drop that `UNIQUE`).
- `tasks` has `UNIQUE (orchestration_id, position)` and `UNIQUE (orchestration_id, title)`: plans reorder and retitle subtasks across versions, so `tasks` is rebuilt.
- The phase 1 dispatcher takes a fixed job list at creation. Dependencies, replans and acceptance need decisions on every change, so leader mode gets its own actor; the phase 1 dispatcher stays for manual mode (rule 1).
- The runner writes the brief and closes stdin; the leader needs stdin kept open (section 5.4).
- Git refuses `a/b` and `a/b/c` as refs at the same time. Phase 1 worker branches are `briareu/<short id>/<slug>`; every new name below is chosen so it can never be the prefix directory or leaf of another (section 6).

## Design

### 1. Shape

```
                    +------------------------------- briareu-core --------------------------------+
 UI / CLI ---api--->|  api  (ApiRequest/ApiResponse, subscribe)                                   |
                    |   |                                                                         |
                    |   v                                                                         |
                    |  orchestrator                                                               |
                    |   manual mode: phase 1 dispatcher (unchanged)                               |
                    |   leader mode: one Conductor task per orchestration (mailbox, serial)       |
                    |     plan versions, dispatch by dependencies, inbox, questions,              |
                    |     accept/merge, checks, review, cleanup, merge into base, restart         |
                    |      ^ tool calls (oneshot replies)        | spawn runners, git, WriteMsg   |
                    |      |                                     v                                |
 leader CLI ---HTTP-+-> mcp (rmcp Streamable HTTP, 127.0.0.1:<port>/mcp, bearer token -> caller)  |
 worker CLI ---HTTP-+-> (workers: ask_leader only, progress every 15 s while waiting)             |
     ^   stdin lines|                                                                             |
     +--------------+-- runner (leader: stream-json stdin kept open; workers: brief then EOF)      |
                    |   store writer (single thread): Transition, Line, Record, Apply(ChangeSet)  |
                    +-----------------------------------------------------------------------------+
```

Rules that hold everywhere:

- The leader is a client of the orchestrator like the UI: every leader action is an MCP tool call that becomes a conductor command, validated, written with log entries, published, and shown in every client.
- One conductor per leader orchestration serializes every decision about it (tool calls, user decisions, worker endings, check endings), so there is no race between, for example, an approval and a worker finishing.
- Every row change of any table is written together with at least one log entry and sets that row's `last_event_id` (extends the phase 1 rule to the new tables).
- The leader never edits files or runs commands (`--tools=Read,Glob,Grep`, no `Bash`); checks run in Briareu, not in the agent.

### 2. Changes to existing core types

**`adapter/mod.rs`**

| Change | Detail |
| --- | --- |
| `AgentRole { Worker, Leader }` (new, `TS`) | Chooses the tool list and permission mode in the adapter |
| `LaunchRequest.role: AgentRole` | Default `Worker` |
| `LaunchRequest.multi_turn: bool` | Stdin stays open; the brief is the first encoded message (section 5.4) |
| `LaunchRequest.mcp: Option<McpAttachment { server_name, url, bearer_token, config_path }>` | Replaces `mcp_config: Option<PathBuf>`, which nothing sets today |
| `LaunchSpec.keep_stdin_open: bool` | The runner then forwards encoded messages instead of closing stdin |
| `AgentAdapter::encode_input(&self, text) -> Option<String>` | One stdin line for a multi-turn session; `None` when the CLI has no multi-turn input |
| `AgentAdapter::mcp_config_file(&self, mcp) -> Option<String>` | Contents the runner writes at `config_path` (mode 0600) before spawning |
| `AgentAdapter::supports_leader(&self) -> bool` | MCP tools plus multi-turn input (rule 3) |
| `validate()` | Rejects `role = Leader` with `BypassPermissions` (rule 7), `multi_turn` on an adapter without `encode_input`, an empty token or URL |

**`adapter/claude_code.rs`**

- Leader launch (role `Leader`): the phase 1 flags with `--tools=Read,Glob,Grep` (`LEADER_TOOLS`), `--permission-mode=acceptEdits` whatever the orchestration chose (no edit tool is available, so it grants nothing), `--input-format=stream-json`, `--allowedTools=mcp__briareu`, `--mcp-config=<file>`, optional `--model`, `--resume`. No `Bash(...)` rules.
- Worker launch in leader mode: the phase 1 flags plus `--allowedTools=mcp__briareu` and `--mcp-config=<file>`.
- `encode_input`: `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"..."}]}}` (verified shape).
- `mcp_config_file`: `{"mcpServers":{"briareu":{"type":"http","url":"http://127.0.0.1:<port>/mcp","headers":{"Authorization":"Bearer <token>"}}}}` (verified shape; no `"timeout"`, progress keeps the call alive).
- `result` line: parse `modelUsage` (sum over models, cache fields mapped like `usage`) into the new `RunResult.session_usage`.
- `tool_progress` lines stay ignored (unknown type); waiting time comes from the worker row.

**`event.rs`**

- `RunResult.session_usage: Option<TokenUsage>` with `#[serde(default)]`: session-cumulative tokens when the provider reports them. Additive, old JSON loads.

**`state.rs`**

- `WorkerState` gains `waiting` (a worker blocked in `ask_leader`), `idle` (leader process alive between turns) and `dormant` (leader process not running, nothing lost; section 5.6). The text enum and the `CHECK` list change together (migration 0002).
- `WorkerRole { Worker, Leader }`; `check_transition(role, from, to)` is role-aware:

| Role | From | To |
| --- | --- | --- |
| worker | phase 1 table | unchanged |
| worker | `running` | also `waiting` |
| worker | `waiting` | `running`, `failed`, `cancelled`, `interrupted` |
| leader | (new) | `starting` |
| leader | `starting` | `running`, `failed`, `cancelled`, `interrupted` |
| leader | `running` | `idle`, `succeeded`, `failed`, `cancelled`, `interrupted` |
| leader | `idle` | `running`, `succeeded`, `failed`, `cancelled`, `interrupted`, `dormant` |
| leader | `failed`, `interrupted`, `dormant` | `starting` (restart, resume, lazy resume) |
| leader | `succeeded`, `cancelled` | none |

- `WorkerState::is_final(role)`: for the leader only `succeeded` and `cancelled` are final.
- `WorkerFailureReason` gains `commit_failed` (rule 17) and `session_ended` (the leader process ended without Briareu closing its stdin).
- `StopReason` gains `Suspend`: like `Shutdown` but ends an idle leader as `dormant`; a leader that is mid-turn still ends `interrupted`.
- `StateReason` gains `Cancel(CancelledBy)`, `CancelledBy`: `user`, `leader`, `replan`, `orchestration`.

**`log.rs`**

- `EntryBody::Orchestrator { record: OrchestratorRecord }` (source `orchestrator`), section 3.4.

**`live.rs`**

- `LiveState::session()` for the leader: every `Completed` sets the base totals (`cost_usd` = latest `total_cost_usd`, tokens = latest `session_usage`, falling back to the sum of per-result `usage` flagged as an estimate); `Usage` events after it add a live estimate for the turn in progress; `usage_final` and `cost_final` are true while no turn is in progress. Costs are never summed across results or runs (verified: cumulative).

### 3. Data model and migration

#### 3.1 Data directory additions

| Item | Path |
| --- | --- |
| Orchestration worktree | `<data>/worktrees/<short id>/_orchestration` |
| Worker worktree, attempt n > 1 | `<data>/worktrees/<short id>/<slug>.<n>` |
| MCP config files | `<data>/run/<worker id>-<run>.mcp.json` (dir 0700, files 0600, deleted when the run ends and at startup) |

#### 3.2 Migration `0002_leader.sql`

Appended to `MIGRATIONS` as `M::up(include_str!("migrations/0002_leader.sql")).foreign_key_check()` (`rusqlite_migration` 2.6.0, verified in its source). `Store::open` applies migrations before it enables `foreign_keys` (verified in `store/mod.rs`), which the table rebuilds below require; the existing pre-migration backup (`briareu.sqlite3.bak-v1`) runs first. Rebuilds follow the SQLite "making other kinds of table schema changes" procedure: create `<t>_new`, copy, drop, rename, recreate indexes.

```sql
-- orchestrations: new columns only.
ALTER TABLE orchestrations ADD COLUMN mode TEXT NOT NULL DEFAULT 'manual' CHECK (mode IN ('manual', 'leader'));
ALTER TABLE orchestrations ADD COLUMN phase TEXT CHECK (phase IN
  ('planning', 'running', 'reviewing', 'awaiting_review', 'completed', 'cancelled'));  -- NULL in manual mode
ALTER TABLE orchestrations ADD COLUMN leader_provider TEXT;
ALTER TABLE orchestrations ADD COLUMN leader_model TEXT;            -- NULL = CLI default
ALTER TABLE orchestrations ADD COLUMN orchestration_branch TEXT;
ALTER TABLE orchestrations ADD COLUMN orchestration_worktree TEXT;
ALTER TABLE orchestrations ADD COLUMN orchestration_tip TEXT;       -- last commit Briareu put on the branch
ALTER TABLE orchestrations ADD COLUMN current_plan_version INTEGER; -- approved
ALTER TABLE orchestrations ADD COLUMN pending_plan_version INTEGER; -- waiting for the user
ALTER TABLE orchestrations ADD COLUMN cleanup TEXT;                 -- JSON CleanupReport (rule 35)
ALTER TABLE orchestrations ADD COLUMN merged_at INTEGER;            -- rule 39
ALTER TABLE orchestrations ADD COLUMN merge_commit TEXT;

-- tasks: rebuilt. Identity of a subtask across plan versions; mutable fields mirror the current plan.
CREATE TABLE tasks_new (
  id                 TEXT PRIMARY KEY,
  orchestration_id   TEXT NOT NULL REFERENCES orchestrations (id),
  ref                TEXT,                      -- 's3' in leader mode, NULL in manual mode
  position           INTEGER NOT NULL,          -- order in the current plan (rule 18)
  title              TEXT NOT NULL,
  slug               TEXT NOT NULL,             -- fixed at creation
  brief              TEXT NOT NULL,
  provider           TEXT NOT NULL DEFAULT 'claude_code',
  model              TEXT,
  depends_on         TEXT NOT NULL DEFAULT '[]',-- JSON TaskId[]
  added_in_version   INTEGER,
  changed_in_version INTEGER,
  removed_in_version INTEGER,                   -- NULL while in the current plan
  accepted_worker_id TEXT REFERENCES workers (id),
  accepted_at        INTEGER,
  accept_commit      TEXT,                      -- merge commit; NULL when nothing was merged
  conflict           TEXT,                      -- JSON { worker_id, files[] } of the last refused acceptance
  last_event_id      INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, slug),
  UNIQUE (orchestration_id, ref)
);
INSERT INTO tasks_new (id, orchestration_id, position, title, slug, brief)
  SELECT id, orchestration_id, position, title, slug, brief FROM tasks;

-- workers: rebuilt. The leader is a row with role 'leader' and no task.
CREATE TABLE workers_new (
  -- every phase 1 column, same names and meaning, except:
  task_id             TEXT REFERENCES tasks (id),
  state               TEXT NOT NULL CHECK (state IN ('queued', 'starting', 'running', 'waiting', 'idle',
                        'dormant', 'succeeded', 'failed', 'cancelled', 'interrupted')),
  -- new:
  role                TEXT NOT NULL DEFAULT 'worker' CHECK (role IN ('worker', 'leader')),
  attempt             INTEGER NOT NULL DEFAULT 1,  -- workers: per task; leader: launch count
  base_commit         TEXT,                        -- commit the worktree was created from
  cancel_by           TEXT CHECK (cancel_by IN ('user', 'leader', 'replan', 'orchestration')),
  cancel_message      TEXT,                        -- the leader's reason (rule 22)
  waiting_question_id TEXT,
  waiting_since       INTEGER,
  leftover_commit     TEXT,                        -- rule 17
  CHECK ((role = 'leader') = (task_id IS NULL)),
  UNIQUE (task_id, attempt)
);
INSERT INTO workers_new (<phase 1 columns>, role, attempt, base_commit)
  SELECT <phase 1 columns>, 'worker', 1,
         (SELECT base_commit FROM orchestrations o WHERE o.id = workers.orchestration_id) FROM workers;
-- indexes: workers_by_orchestration, workers_by_last_event (as before);
-- workers_active ON workers (state) WHERE state IN ('queued','starting','running','waiting','idle');
-- CREATE UNIQUE INDEX one_leader ON workers (orchestration_id) WHERE role = 'leader';

-- events: rebuilt only to allow source 'orchestrator' (a CHECK cannot be altered).
CREATE TABLE events_new (<same columns>,
  source TEXT NOT NULL CHECK (source IN ('agent', 'runner', 'orchestrator')), ...);
INSERT INTO events_new (<columns>) SELECT <columns> FROM events;   -- ids kept

-- then: DROP TABLE tasks/workers/events; ALTER TABLE <t>_new RENAME TO <t>; recreate indexes.

CREATE TABLE plan_versions (
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  version          INTEGER NOT NULL,              -- 1-based per orchestration
  author           TEXT NOT NULL CHECK (author IN ('leader', 'user')),
  based_on         INTEGER,                       -- approved version it changes; NULL for the first plan
  edits_version    INTEGER,                       -- the proposal a user edit started from
  rationale        TEXT NOT NULL,                 -- leader rationale or replan reason; '' for user edits
  plan             TEXT NOT NULL,                 -- JSON PlanBody (refs, titles, briefs, models, deps, reruns)
  status           TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'edited', 'superseded')),
  feedback         TEXT,
  created_at       INTEGER NOT NULL,
  decided_at       INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (orchestration_id, version)
);

CREATE TABLE questions (
  id                   TEXT PRIMARY KEY,
  orchestration_id     TEXT NOT NULL REFERENCES orchestrations (id),
  ref                  TEXT NOT NULL,             -- 'q4'
  asked_by_worker_id   TEXT NOT NULL REFERENCES workers (id),  -- the leader row or a worker
  addressed_to         TEXT NOT NULL CHECK (addressed_to IN ('leader', 'user')),
  forwards_question_id TEXT REFERENCES questions (id),
  question             TEXT NOT NULL,
  context              TEXT,                      -- why it is asked (rule 28)
  tool_use_id          TEXT,                      -- _meta["claudecode/toolUseId"]
  state                TEXT NOT NULL CHECK (state IN ('open', 'answered', 'closed')),
  answer               TEXT,
  answered_by          TEXT CHECK (answered_by IN ('leader', 'user')),
  close_reason         TEXT,                      -- worker_ended, removed_by_replan, orchestration_ended
  created_at           INTEGER NOT NULL,
  answered_at          INTEGER,
  last_event_id        INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, ref)
);

CREATE TABLE leader_inbox (                       -- everything Briareu tells the leader
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  seq              INTEGER NOT NULL,              -- delivery order
  kind             TEXT NOT NULL,                 -- LeaderNotice kind (section 5.5)
  body             TEXT NOT NULL,                 -- JSON LeaderNotice
  created_at       INTEGER NOT NULL,
  delivered_at     INTEGER,                       -- written to the leader's stdin
  delivered_run    INTEGER,                       -- leader attempt that received it
  settled_at       INTEGER,                       -- a result line followed the delivery
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, seq)
);

CREATE TABLE checks (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  ref              TEXT NOT NULL,                 -- 'c2'
  commands         TEXT NOT NULL,                 -- JSON string[]
  state            TEXT NOT NULL CHECK (state IN ('running', 'finished', 'cancelled', 'interrupted')),
  results          TEXT NOT NULL DEFAULT '[]',    -- JSON CheckCommandResult[]
  requested_at     INTEGER NOT NULL,
  ended_at         INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, ref)
);

CREATE TABLE review_summaries (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  round            INTEGER NOT NULL,              -- 1, 2, ... (rule 34)
  plan_version     INTEGER NOT NULL,
  body             TEXT NOT NULL,                 -- JSON SummaryBody (rule 32)
  changed_files    TEXT NOT NULL,                 -- JSON ChangedFile[], orchestration branch vs base
  branch_commit    TEXT NOT NULL,                 -- tip the summary describes
  state            TEXT NOT NULL CHECK (state IN ('pending', 'approved', 'changes_requested')),
  feedback         TEXT,
  created_at       INTEGER NOT NULL,
  decided_at       INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, round)
);
-- one "<table>_by_last_event" index per new table and on tasks; questions_open partial index.
```

Notes:

- **Backfill:** manual orchestrations get `mode = 'manual'`, `phase` NULL; their workers `role = 'worker'`, `attempt = 1`, `base_commit` = the orchestration's base. Nothing else changes for them (rule 1).
- **Ids and cursors survive:** event ids are copied, and `ALTER TABLE ... RENAME` carries the `AUTOINCREMENT` sequence over, so a client cursor stays valid. A migration test asserts that the first event written after migrating has an id above every old one.
- **Rollback:** no down migration (phase 1 policy, 3.6): install the previous build and restore `briareu.sqlite3.bak-v1`. A phase 1 binary refuses the new schema with `SchemaTooNew`.
- **Zero downtime:** not applicable (local app, migrations run at open before the writer starts). The `events` copy is proportional to the log size; it runs once, inside the migration transaction.
- **Refs** (`s3`, `q4`, `c2`) are short per-orchestration names the leader and the user read; the conductor assigns the next number from the highest one stored (plan JSON for subtasks, tables for questions and checks), never reusing one.

#### 3.3 Writer: change sets

`WriteMsg::Apply(ChangeSet)` (new) applies orchestrator decisions atomically:

```rust
pub(crate) struct ChangeSet {
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) entries: Vec<NewEntry>,     // { worker_id, body: EntryBody }; at least one
    pub(crate) changes: Vec<RowChange>,    // applied in order
    pub(crate) ack: Option<Ack<u64>>,      // id of the last entry
}
pub(crate) enum RowChange {
    InsertOrchestration(OrchestrationInsert), PatchOrchestration(OrchestrationPatch),
    InsertTask(TaskRow), PatchTask(TaskId, TaskPatch),
    InsertWorker(WorkerInsert), PatchWorker(WorkerId, WorkerPatch),
    TransitionWorker { id: WorkerId, to: WorkerState, reason: Option<StateReason>, message: Option<String>, patch: WorkerPatch },
    InsertPlanVersion(PlanVersionRow), PatchPlanVersion(OrchestrationId, u32, PlanVersionPatch),
    InsertQuestion(QuestionRow), PatchQuestion(QuestionId, QuestionPatch),
    InsertInbox(InboxRow), PatchInbox(InboxId, InboxPatch),
    InsertCheck(CheckRow), PatchCheck(CheckId, CheckPatch),
    InsertSummary(SummaryRow), PatchSummary(SummaryId, SummaryPatch),
}
```

- One savepoint per change set: an invalid transition (role-aware table) or a constraint error rolls the whole set back and answers `Err`; the rest of the batch commits.
- A set without entries is refused (`WriteError::NoEntry`): the "row change without entry" rule is enforced, not just documented.
- `TransitionWorker` writes its own `state_changed` entry, as `WriteMsg::Transition` does.
- Every changed row gets `last_event_id` = the id of the set's last entry.
- `CommittedBatch` gains the re-read rows of each new kind: `tasks`, `plans`, `questions`, `inbox`, `checks`, `summaries`.
- `finish_orchestration_if_done` applies to manual orchestrations only; leader orchestrations get `finished_at` with `phase` `completed` or `cancelled`.
- `Recover` gains the leader rules of 5.6.
- The runner keeps `Transition`, `Line` and `Record` unchanged. Who writes which worker transition: the runner writes all of them except `running <-> waiting`, which the conductor writes (the MCP handler knows when a question starts and ends). The writer's table arbitrates the only overlap (`waiting -> failed/cancelled/interrupted` from the runner wins over a late `waiting -> running`, which is then refused and ignored).

#### 3.4 Orchestrator records (`log.rs`)

`OrchestratorRecord`, `#[serde(tag = "kind", rename_all = "snake_case")]`, additive like `RunnerRecord`. Orchestration-level records go in the leader row's log; subtask-level ones in the worker's log.

| `kind` | Log | Fields | Written when |
| --- | --- | --- | --- |
| `stage_changed` | leader | `phase` | Phase changes |
| `leader_input` | leader | `notice_kind`, `inbox_id`, `text` | A line is written to the leader's stdin (rule 40: what the leader was told) |
| `plan_proposed` | leader | `version`, `replan: bool` | Valid `propose_plan` |
| `plan_refused` | leader | `errors: FieldError[]` | Invalid `propose_plan` (rule 10, edge case "invalid plans") |
| `plan_edited` | leader | `version`, `from_version` | User edit saved with an approval |
| `plan_approved` / `plan_rejected` | leader | `version`, `feedback` | Rules 12, 24 |
| `question_asked` | asker | `question_id`, `ref`, `addressed_to`, `forwards` | Rules 8, 26, 27 |
| `question_answered` / `question_closed` | asker | `question_id`, `by` / `reason` | Rules 27, 28, edge case "replan removes a waiting worker" |
| `message_received` | leader | `inbox_id`, `text` | Rule 28a |
| `result_accepted` | worker | `commit: Option` | Rule 19 |
| `merge_conflict` | worker | `files` | Rule 20 |
| `leftover_committed` | worker | `commit` | Rule 17 |
| `check_requested` / `check_refused` | leader | `check_id`, `commands` / `commands`, `reasons` | Rule 31 |
| `check_command_finished` | leader | `check_id`, `index`, `command`, `exit_code`, `signal`, `duration_ms`, `timed_out`, `output` (tail, at most 1 MiB), `output_truncated` | Rule 31 |
| `summary_submitted` / `review_decided` | leader | `summary_id` / `summary_id`, `approved`, `feedback` | Rules 32 to 34 |
| `tool_refused` | caller | `tool`, `message` | A tool call refused by the autonomy or state rules |
| `cleanup_finished` | leader | `CleanupReport` | Rule 35 |
| `merge_into_base` | leader | `branch`, `outcome` | Rule 39 |

### 4. MCP server (`mcp/`)

**Choice:** `rmcp` 3.9.0 (the official Rust SDK; features `server`, `transport-streamable-http-server`, default features off) served with `axum` 0.8.9 (`http1`, `tokio`). Verified 2026-11-08 by reading the published 3.9.0 source: `StreamableHttpService` is a tower service; `StreamableHttpServerConfig` has `sse_keep_alive`, `legacy_session_mode` (default true), `json_response`, a `cancellation_token`, `allowed_hosts` (loopback only by default, against DNS rebinding) and a request body limit; the request's `http::request::Parts` reach handlers through `RequestContext::extensions`; `Peer<RoleServer>::notify_progress(ProgressNotificationParam)` exists and the local session manager routes a progress notification to the stream of the request whose `progressToken` it carries; `RequestContext.ct` is cancelled when the client cancels; it supports protocol versions from 2025-06-18 to 2026-07-28. Not verified: which protocol version Claude Code 2.1.319 negotiates with it (step 1 and 9 check it with the real CLI). Alternatives in "Alternatives considered".

| Item | Value |
| --- | --- |
| Bind | `127.0.0.1:0` (OS-chosen port), started when the first leader orchestration needs it, stopped at shutdown after the agents |
| Path | `/mcp` |
| Auth | `Authorization: Bearer <token>`, checked by an axum layer before `rmcp`: missing or unknown is `401`; the layer puts the resolved `Caller` in the request extensions |
| Origin | Any request carrying an `Origin` header is `403` (no browser has a reason to call it) |
| Host | `rmcp` default allowlist (`localhost`, `127.0.0.1`, `::1`) |
| Tokens | 32 bytes from `getrandom` 0.4.3, hex; one per agent run (each leader launch, each worker); in memory only, never stored or logged; revoked when the run ends |
| Caller | `Leader { orchestration_id, worker_id, run }` or `Worker { orchestration_id, worker_id }` |
| Sessions | `rmcp` `LocalSessionManager`; the token identifies the caller on every request, the MCP session does not |
| Server name | `briareu`: tools appear as `mcp__briareu__<tool>` in the stream |

`tools/list` answers per caller: a worker sees only `ask_leader`, the leader sees the leader tools. `tools/call` checks the role again, validates the arguments (serde plus the size limits of 5.9), and sends a `ConductorCommand::Tool { caller, tool, args, tool_use_id, reply }` to the orchestration's conductor; the handler awaits the reply. Tool input schemas come from `schemars` derives (`rmcp` depends on `schemars` 1.x). Results are `CallToolResult` with one text block holding compact JSON plus `structuredContent`; refusals are `isError: true` with a message the model can act on, and a `tool_refused` entry.

**Leader tools.** All return immediately (none waits for the user); decisions come back later as notices (5.5).

| Tool | Arguments | Result | Refused when (rule) |
| --- | --- | --- | --- |
| `get_status` | `{ include_briefs?: bool }` | Phase, current plan (refs, titles, deps, subtask status, latest worker state), pending plan version, open questions, running checks, branch and tip, allowlist, concurrency | never |
| `propose_plan` | `{ rationale, subtasks: PlanSubtaskInput[] }` | `{ version, refs: { key: ref }, status: "submitted; the user's decision will arrive as a message" }` | invalid plan with every error (10); a plan already pending; phase `awaiting_review`, `completed`, `cancelled` |
| `ask_user` | `{ question, context?, about_question?: ref }` | `{ question: ref, status: "sent; the answer will arrive as a message" }` | terminal phase (8, 27, 28) |
| `answer_worker` | `{ question: ref, answer }` | `{ delivered: true }` | not an open question to the leader (27) |
| `read_result` | `{ subtask: ref, path?: string }` | Final message, changed files, numstat, leftover commit, denials; with `path`, that file's diff against the worker's base, cut at 50 KB | no ended attempt (19) |
| `accept_result` | `{ subtask: ref }` | `{ merged: true, commit }`, `{ merged: false, reason: "no changes" }` or `{ conflict: true, files }` | latest attempt not `succeeded`; already accepted; touched by the pending replan (25); a check running (6.4); branch missing or changed by hand |
| `cancel_worker` | `{ subtask: ref, reason }` | `{ cancelling: true }` | no active worker (22) |
| `run_checks` | `{ commands: string[] }` | `{ check: ref, status: "started; results will arrive as a message" }` | any command outside the allowlist (all refused, nothing runs) or with shell operators; a check already running (31) |
| `submit_summary` | `{ subtasks: [{ subtask: ref, summary }], checks: ref[], known_issues, recommendation }` | `{ summary: id, status: "submitted; the user's decision will arrive as a message" }` | phase not `reviewing`; a subtask of the current plan missing; unknown check (32) |

`PlanSubtaskInput { key, title, brief, provider?, model?, depends_on: string[], rerun?: bool }`: `key` is an existing ref (keep or change that subtask) or any other unique string (a new subtask); `depends_on` lists keys. A plan proposed while an approved one exists is a replan (rule 23): the full new plan, from which the diff is computed (5.3).

**Worker tool.**

| Tool | Arguments | Behavior |
| --- | --- | --- |
| `ask_leader` | `{ question, context? }` | Creates the question (`tool_use_id` from `_meta`), moves the worker `running -> waiting` (rule 26), queues a `worker_question` notice, then waits for the answer. While waiting it sends `notifications/progress` with the call's `progressToken` every `mcp_progress_interval` (15 s; verified to reset Claude Code's 300 s idle timer). The answer returns as the tool result and the worker goes back to `running` before the result is sent. If the worker is stopped, the wait ends and the question is closed (`worker_ended` or `removed_by_replan`). No deadline (rule 28, edge case "hours"); step 1 checks a wait over one hour with the real CLI, and if it finds an absolute cap, the handler returns before it with "no answer yet, call `ask_leader` again with `{ "question": "<ref>" }`" (open question 7). |

### 5. Conductor (`orchestrator/leader/`)

One tokio task per leader orchestration, created at creation, or lazily (state loaded from the database) when a command reaches an orchestration that has none after a restart. Mailbox `mpsc::Sender<ConductorCommand>` (capacity 256), registered in the orchestrator registry. Commands: API calls (with a oneshot reply), tool calls (oneshot reply), runner signals (`LeaderSignal::{Spawned, TurnStarted, TurnEnded { is_error, message }, Exited(WorkerOutcome)}`, `WorkerEnded(WorkerOutcome)`), check endings, repository watcher alerts, shutdown. It keeps an in-memory model (orchestration row, plan versions, tasks, latest attempt per task, open questions, inbox cursor, running check) and updates it only after the writer acknowledged the change set.

| File | Contents |
| --- | --- |
| `leader/mod.rs` | `Conductor`, `ConductorHandle`, command loop, model loading |
| `leader/create.rs` | `create_leader_orchestration` (5.1) |
| `leader/plan.rs` | `PlanBody`, validation (5.3), diff, cycle check (Kahn), ref assignment; pure, unit-tested |
| `leader/dispatch.rs` | Ready set and starts (5.2) |
| `leader/inbox.rs` | `LeaderNotice`, rendering, delivery and settling (5.5) |
| `leader/questions.rs` | `ask_user`, `answer_worker`, `ask_leader`, `answer_question`, closing |
| `leader/accept.rs` | Accept, merge, conflicts (6.3) |
| `leader/checks.rs` | Allowlist matching, check runs (6.4) |
| `leader/review.rs` | Summary, approve result, request changes, cleanup, merge into base (6.5, 6.6) |
| `leader/session.rs` | Leader launch, restart, resume, lazy resume, stop (5.6) |
| `leader/prompts.rs` | Leader brief, worker brief footer, notice texts (snapshot-tested) |

#### 5.1 Creation (rules 2, 3, 14)

`create_leader_orchestration(NewLeaderOrchestration)`: validate (goal, repository, concurrency, allowlist, bypass, model: phase 1 rules; leader provider must have an adapter that `supports_leader` and must be found on the host, else `leader_unavailable`), preflight with the dirty-tree confirmation, then under the repository lock: `git branch <orchestration branch> <base commit>` and `git worktree add <orchestration worktree> <orchestration branch>` (refusing an existing branch or path, as phase 1 does). One change set inserts the orchestration (`mode = 'leader'`, `phase = 'planning'`, `orchestration_tip = base`), the leader row (`role = 'leader'`, `state = 'starting'`, branch and worktree = the orchestration's) and a `stage_changed` entry. Then the conductor starts and launches the leader (5.6). No task rows exist yet (rule 2).

#### 5.2 Dispatch (rules 6, 16, 18, 21, 25, 26, 37)

After every change the conductor runs `dispatch()`:

- Gate: the leader is `starting`, `running` or `idle` (rule 37: nothing starts while it is stopped); the phase is `running`, or a replan is pending over a running plan.
- Active workers = rows in `queued`, `starting`, `running` or `waiting` (a waiting worker keeps its slot, rule 26; the leader never counts, rule 6).
- Ready subtask: in the current plan, not removed, every dependency accepted, no active attempt, latest attempt absent or marked for a rerun by the approved plan, and not held by the pending plan (changed, removed or rerun there, rule 25).
- While active < concurrency, the first ready subtask by plan position (rule 18) starts: one change set inserts its worker (`queued`, `attempt` n, branch and worktree from 6.1, `base_commit` = the conductor's `orchestration_tip`), then `run_worker` is spawned with the phase 1 claim (`WorkerSlot`). The base is the branch tip at that moment (rule 16); the conductor checks first that `refs/heads/<orchestration branch>` still equals its tip, otherwise it stops dispatching and reports `orchestration_branch_changed` (edge case).
- Worker brief: the subtask brief, then the footer from `prompts.rs` (use `ask_leader` instead of guessing on decisions that affect other subtasks; do not merge or push; for a rerun, the branch of the previous attempt to inspect with read-only git commands).
- A failed, cancelled or interrupted attempt leaves its dependents `planned` with `blocked_by` set (rule 21); the rest keeps running.

#### 5.3 Plans and replans (rules 8 to 13, 23 to 25, 34)

- **Validation** (`plan.rs`, same code for the leader and the user): 0 to `tasks_max` subtasks; `key` non-empty, at most 40 characters, unique; title non-empty after trim, at most `title_max`, unique; brief non-empty, at most `brief_max`; provider `claude_code` and installed (else "unavailable provider"); model trimmed, empty means CLI default, at most 200 characters; every dependency a key of the same plan, not itself, no duplicates, no cycle; for a replan, subtasks accepted in the current plan must be present and unchanged; `rerun` only on an ended, unaccepted subtask; leader rationale non-empty, at most 10 000 characters. Errors are `FieldError`s (`subtasks[2].depends_on[0]`), returned all at once.
- **Approval needs at least one subtask** (edge case "empty plan": the user rejects or cancels): `approve_plan` refuses an empty resulting plan with a field error, and the UI disables Approve with the reason.
- **Proposal:** valid plan gets the next version, `status = 'pending'`, refs for new keys; `pending_plan_version` set; `plan_proposed` entry. A second proposal while one is pending is refused.
- **User edit and approval** (rules 11 to 13): `approve_plan { version, edited? }`. With `edited`, one change set inserts version n+1 (`author = 'user'`, `edits_version`, `based_on` unchanged), marks the proposal `edited`, approves n+1; without, it approves the proposal. `reject_plan { version, feedback }` marks it `rejected` and queues a `plan_rejected` notice. Both answer `conflict` when the version is no longer pending.
- **Applying an approved plan:** insert task rows for new subtasks (slug from `slug::unique_slugs` against every slug the orchestration ever used), patch changed ones (`changed_in_version`, `position`), mark removed ones (`removed_in_version`); cancel the active worker of a removed subtask (`cancel_by = 'replan'`) and close its open question (`removed_by_replan`); a changed subtask with an active worker is cancelled and runs again with the new definition (open question 1); reruns become ready when their dependencies are accepted. Set `current_plan_version`, clear the pending one, phase `running`, queue `plan_approved` with the diff, dispatch.
- **Diff** (rule 24): against `based_on`, by ref: `added`, `removed`, `changed` (fields: title, brief, provider, model, depends_on, position), `rerun`. Stored nowhere: computed on read (`PlanVersionView.diff`).
- **Autonomy** (rule 23): the only tool that changes the plan is `propose_plan`, and it only creates a pending version. Accept, answer, ask, cancel and checks are the other tools; nothing else exists.

#### 5.4 Leader session process (rules 4, 5, 7, 28a, 37)

- Launch (`session.rs`): `LaunchRequest { role: Leader, multi_turn: true, mcp: Some(...), model: leader_model, resume_session_id }` in the orchestration worktree; a fresh token and config file per launch; `attempt` += 1.
- Runner (`runner.rs`): with `keep_stdin_open`, a writer task writes the brief line, then forwards lines from an `mpsc::Receiver<String>` owned by the conductor (`LeaderInput`); dropping the sender closes stdin (approval, rule 35). The runner owns every leader transition: `starting -> running` after the spawn, `running -> idle` after each `result` line, `idle -> running` when it writes a line. It sends `LeaderSignal`s to the conductor.
- A `result` with `is_error` (API error, not logged in) stops the process (stdin closed, then the phase 1 stop) and ends the leader `failed(result_error)` with the message and hints; exit without Briareu closing stdin is `failed(session_ended)` (code 0) or the phase 1 reasons. The phase becomes "leader stopped" (rule 37).
- Leader brief (`prompts.rs`): role and autonomy rules (23), goal, repository and base commit, orchestration branch, concurrency, allowlist, the tools and when to use each, "start by reading the repository, ask the user only what you cannot find, then call `propose_plan`".

#### 5.5 Leader inbox (rules 19, 21, 27, 28a, 30, 37)

Everything Briareu tells the leader is an inbox row first, then a stdin line. `LeaderNotice` kinds: `plan_approved` (version, diff, edited by the user), `plan_rejected` (feedback), `user_answer` (question, answer, forwarded worker question), `worker_question`, `worker_succeeded` (final message cut at 4 000 characters, changed files, numstat, leftover commit, denials), `worker_failed` (reason, message, stderr tail), `worker_cancelled` (by whom, why), `worker_interrupted`, `check_finished` (per command: exit code, duration, last 8 000 characters of output), `all_accepted` (review now, rule 30), `changes_requested` (feedback), `user_message` (rule 28a), `restarted` (5.6).

- Text: a header line `[briareu <kind> #<seq>]` then plain sentences with refs, rendered by `prompts.rs`.
- Delivery: when the leader is `starting`, `running` or `idle`, every undelivered row is written in `seq` order (`delivered_at`, `delivered_run`, a `leader_input` entry). A row written mid-turn is folded into the running turn after its current step (verified), which is sooner than "right after its current turn" (rule 28a; open question 8).
- Settling: the next `result` line settles every row delivered before it.
- While the leader is stopped, rows accumulate; a restart re-sends delivered but unsettled rows (marked "re-sent") and then the undelivered ones.

#### 5.6 Stops, restarts and resume (rules 36, 37, 38; edge cases)

| Situation | Leader row | Workers | Display stage | Action |
| --- | --- | --- | --- | --- |
| Leader crashes, errors, not logged in | `failed` with reason and hints | keep running; none starts; nothing accepted | `leader_stopped` | **Restart leader** (`restart_leader`) |
| App closes or crashes while a turn runs, a worker or a check is active | `interrupted` | `interrupted` (phase 1), checks `interrupted` | `interrupted` | **Resume** (`restart_leader`) |
| App closes or crashes while the leader is idle and nothing else is active (for example a plan waits for approval) | `dormant` | none active | the phase (still awaiting approval) | none: the next notice starts it |
| Orchestration cancelled (rule 36) | `cancelled` | `cancelled` (`cancel_by = 'orchestration'`), questions closed, checks cancelled | `cancelled` | none |
| Result approved (rule 35) | stdin closed, `succeeded` | already ended | `completed` | Merge (rule 39) |

- Shutdown stops the leader with `Suspend` when it is idle and the orchestration has no active worker or check, else `Shutdown`; recovery applies the same rule to rows left `starting`, `running` or `idle`.
- `restart_leader`: allowed when the leader is `failed` or `interrupted`; refused while the repository is missing or the orchestration branch is missing or changed (edge case). Relaunch with `--resume=<session_id>` (a fresh launch with the original brief when no session ever started), first message a `restarted` notice: why it stopped, and for `interrupted` the list of interrupted subtasks with "propose a replan to run them again" (rule 38: nothing starts on its own, since interrupted attempts need a rerun in an approved plan). Then the queued notices.
- **Lazy resume** of a `dormant` leader: queuing a notice (the user approves, rejects, answers, sends a message, decides the review) launches it with `--resume`. This is how "after a restart it still waits" works without a Resume click (open question 2).
- Leader cost across runs: the latest `total_cost_usd` is the session total (never summed, 2).
- The repository watcher (phase 1) also stops the leader (`failed(repo_missing)`) when the repository disappears (edge case).

### 6. Git

#### 6.1 Names (rule 14; ref collisions)

| Ref or path | Name | Why it cannot collide |
| --- | --- | --- |
| Orchestration branch | `briareu/<goal slug, at most 40>-<short id>` | A short id is 8 hex digits with no `-`, so this leaf never equals a phase 1 directory `briareu/<short id>`, and no ref lives under it |
| Worker branch, attempt 1 | `briareu/<short id>/<slug>` | Phase 1 scheme |
| Worker branch, attempt n > 1 | `briareu/<short id>/<slug>.<n>` | Slugs are `[a-z0-9-]`, so `<slug>.<n>` is never another slug and never a directory |
| Orchestration worktree | `<data>/worktrees/<short id>/_orchestration` | `_` is not a slug character |

`slug.rs` gains `orchestration_branch`, `orchestration_worktree`, `attempt_branch`, `attempt_worktree`, `unique_slugs_with_taken`.

#### 6.2 New `git.rs` operations

| Operation | Command |
| --- | --- |
| Create the orchestration branch | `git -C <root> branch <name> <base>` (refuse an existing branch) |
| Worktree on an existing branch | `git -C <root> worktree add <path> <branch>` |
| Branch tip | `git -C <root> rev-parse --verify --quiet refs/heads/<branch>^{commit}` |
| Commit leftovers (rule 17) | `git -C <wt> status --porcelain=v1 -z` non-empty, then `git -C <wt> add -A` and `git -C <wt> commit --no-verify -m "Briareu: uncommitted work of <ref> <title>"` |
| Commits ahead | `git -C <root> rev-list --count <base>..<branch>` |
| Numstat | `git -C <root> diff --numstat -z --no-renames <base> <branch>` |
| File diff | `git -C <root> diff --no-ext-diff <base> <branch> -- <path>` |
| Merge (6.3, 6.6) | `git -C <wt> merge --no-ff --no-edit --no-verify -m <msg> <branch>`; on failure `git -C <wt> diff --name-only -z --diff-filter=U`, `git -C <wt> merge --abort`, then `rev-parse HEAD` must equal the previous tip |
| Remove a worktree | `git -C <root> worktree remove --force <path>`, then `git -C <root> worktree prune` |
| Delete a branch | `git -C <root> branch -D <branch>` |
| Current branch and cleanliness | phase 1 `head_ref` and `dirty_paths` |

Commits made by Briareu use the repository's configured identity, or `-c user.name=Briareu -c user.email=briareu@localhost` when none is configured (open question 4). All calls keep the phase 1 rules (argument arrays, scrubbed `GIT_*` variables, `git_timeout`).

#### 6.3 Accepting a result (rules 15, 17, 19, 20)

- Rule 17 runs in the runner, leader mode only: after the process exits and `classify_exit` says `succeeded`, the runner commits leftovers in the worker worktree, records `leftover_committed`, then computes changed files against the worker's `base_commit`. A failed commit ends the worker `failed(commit_failed)` with git's message.
- `accept_result` (conductor, under the repository lock): no commits ahead of the worker's base gives "accepted, nothing merged" (`accept_commit` NULL; edge case). Otherwise merge in the orchestration worktree. Success: new tip, one change set (task accepted, `orchestration_tip`, `result_accepted` in the worker log, `stage_changed` when every subtask of the current plan is now accepted). Conflict: abort, the branch and worktree are as before, `task.conflict` with the files, `merge_conflict` entry, and the files in the tool result (rule 20). Any other merge failure (for example untracked files in the way) is a refusal with git's message, after the same abort.
- The orchestration branch is written only here and never by agents (rule 15): the leader has no edit tool, and workers work on their own branches.

#### 6.4 Checks (rule 31)

- Matching: `shlex` 2.0.1 splits the command (refused if it does not parse); a token that is a shell operator (`;`, `&&`, `||`, `|`, `&`, `>`, `>>`, `<`, `2>`, or containing `` ` `` or `$(`) is refused; the command is allowed when the tokens of an allowlist entry are a prefix of its tokens (`npm test` allows `npm test -- --grep x`, not `npm testing`). Executed without a shell.
- One check at a time per orchestration, in the orchestration worktree; commands run in order, each in its own process group, with the environment of Briareu minus the `GIT_*` selection variables, stdout and stderr captured (tail of 1 MiB per command), and `check_timeout` (30 min) per command (open question 5).
- `accept_result` is refused while a check runs, so a merge never changes files under a running test; the refusal says which check to wait for.
- Each command ends with a `check_command_finished` entry; the end queues a `check_finished` notice.

#### 6.5 Review, approval and cleanup (rules 30, 32 to 35)

- `all_accepted`: when the last subtask of the current plan is accepted and no plan is pending, phase `reviewing` and an `all_accepted` notice.
- `submit_summary`: stores the body, `changed_files` (`git diff --name-status` base to tip, the phase 1 parser) and `branch_commit`; phase `awaiting_review`.
- `approve_result { summary_id }`: summary `approved`, phase `completed`, `finished_at`; close the leader's stdin (it ends `succeeded`); then cleanup in the background: remove every worker worktree, delete every worker branch, remove the orchestration worktree, keep the orchestration branch. Errors do not undo the approval; they are listed in `CleanupReport { removed_worktrees, deleted_branches, errors: [{ target, message }] }` with a `cleanup_finished` entry.
- `request_changes { summary_id, feedback }`: summary `changes_requested`, phase `planning`, `changes_requested` notice; the leader's replan, once approved, runs and ends with a new summary (round + 1, no limit).

#### 6.6 Merge into the user's branch (rule 39)

`get_merge_status` computes availability; `merge_into_base` re-checks and merges, under the repository lock:

| Check, in order | Blocker |
| --- | --- |
| Phase `completed` | `not_completed` |
| `base_ref` exists | `detached_start` (no merge action) |
| Not merged yet | `already_merged` |
| Repository present | `repo_missing` |
| Orchestration branch exists and equals `orchestration_tip` | `orchestration_branch_missing`, `orchestration_branch_changed` |
| `HEAD` is `base_ref` | `branch_not_checked_out { current }` |
| Working tree clean (phase 1 `dirty_paths`, untracked included) | `dirty_tree { count, paths }` |

Then `git -C <repo> merge --no-ff --no-edit -m "Briareu: <goal> (<short id>)" <orchestration branch>` (hooks run: it is the user's branch, open question 3). On conflict: collect files, `git merge --abort`, verify `HEAD` unchanged; outcome `conflicts { files }`, nothing changed. A clean tree makes the abort lossless. Success sets `merged_at` and `merge_commit`.

### 7. Core API

New `ApiRequest` / `ApiResponse` variants (same envelope as phase 1):

| Method | Params | Result | Errors |
| --- | --- | --- | --- |
| `create_leader_orchestration` | `NewLeaderOrchestration { goal, repo_path, leader: { provider, model? }, concurrency?, allowed_commands, bypass_permissions, confirm_dirty }` | `OrchestrationDetail` | `invalid_input`, repo errors, `dirty_tree_unconfirmed`, `leader_unavailable` |
| `get_plan_version` | `{ orchestration_id, version }` | `PlanVersionView` (never cut) | `not_found` |
| `approve_plan` | `{ orchestration_id, version, edited?: PlanInput }` | `OrchestrationDetail` | `not_found`, `conflict` (not pending), `invalid_input` (field errors) |
| `reject_plan` | `{ orchestration_id, version, feedback }` | `OrchestrationDetail` | `not_found`, `conflict`, `invalid_input` |
| `answer_question` | `{ question_id, answer }` | `QuestionView` | `not_found`, `conflict` (closed, answered, or addressed to the leader), `invalid_input` |
| `send_leader_message` | `{ orchestration_id, text }` | `LeaderMessageView` | `not_found`, `conflict` (completed or cancelled), `invalid_input` |
| `approve_result` | `{ orchestration_id, summary_id }` | `OrchestrationDetail` | `not_found`, `conflict` |
| `request_changes` | `{ orchestration_id, summary_id, feedback }` | `OrchestrationDetail` | `not_found`, `conflict`, `invalid_input` |
| `get_merge_status` | `{ orchestration_id }` | `MergeStatus { target_branch, available, blocker? }` | `not_found` |
| `merge_into_base` | `{ orchestration_id }` | `MergeOutcome { merged, commit?, blocker? }` | `not_found` |
| `restart_leader` | `{ orchestration_id }` | `OrchestrationDetail` | `not_found`, `conflict`, `orchestration_branch_missing`, `orchestration_branch_changed`, `repo_not_found` |
| `cancel_orchestration` | `{ orchestration_id }` | `OrchestrationDetail` | `not_found`, `conflict` (terminal or manual mode) |

`cancel_worker` keeps working in leader mode for the user (`cancel_by = 'user'`; the leader gets a `worker_cancelled` notice; open question 6). Auth: in-process callers as in phase 1; the remote transport of phase 2.5 authenticates through SSH.

View changes (all `TS`, in `src/bindings/`):

| Type | Change |
| --- | --- |
| `AppInfo` | `leaders: LeaderOption[] { provider, label, installed, supports_tools }`; `last_leader: { provider, model } \| null` (from the newest leader orchestration, rule 3) |
| `Limits` | `message_max` 20 000, `feedback_max` 20 000, `answer_max` 20 000, `key_max` 40, `model_max` 200, `rationale_max` 10 000 |
| `OrchestrationSummary` | `mode`, `stage: OrchestrationStage \| null`, `leader: LeaderBrief \| null { worker_id, provider, model, state, usage, usage_final, cost_usd, cost_final }`, `needs_user: NeedsUser { plan_version, questions, review, leader_action: restart \| resume \| null }`, `orchestration_branch`, `merge: { commit, at } \| null`, `cleanup`. `worker_counts` (gains `waiting`) excludes the leader; `totals` include it (rule 5). |
| `OrchestrationStage` | `planning`, `awaiting_approval`, `running`, `reviewing`, `awaiting_review`, `completed`, `cancelled`, `leader_stopped`, `interrupted`, derived in that order of precedence: terminal phase, leader `interrupted`, leader `failed`, pending plan, phase |
| `OrchestrationDetail` | `subtasks: SubtaskView[]`, `plans: PlanVersionView[]`, `questions`, `checks`, `summaries`, `leader_messages` (empty in manual mode) |
| `WorkerView` | `role`, `task_id` and `position` optional, `attempt`, `base_commit`, `cancellation: { by, message } \| null`, `waiting: { question_id, since } \| null`, `leftover_commit` |
| `SubtaskView` (new) | `id`, `ref`, `position`, `title`, `slug`, `brief` (cut at 16 KiB, `brief_truncated`), `provider`, `model`, `depends_on` (ids and refs), `status: planned \| ready \| active \| succeeded \| accepted \| conflict \| failed \| cancelled \| interrupted \| removed`, `blocked_by`, `held_by_version`, `latest_worker_id`, `attempts`, `accepted: { worker_id, at, commit } \| null`, `conflict: { worker_id, files } \| null`, `last_event_id` |
| `PlanVersionView` (new) | `version`, `author`, `based_on`, `edits_version`, `rationale`, `status`, `feedback`, `created_at`, `decided_at`, `subtasks: { ref, title, brief, brief_truncated, provider, model, depends_on, rerun }[]`, `diff: PlanDiff \| null`, `last_event_id` |
| `QuestionView`, `LeaderMessageView`, `CheckView`, `ReviewSummaryView` (new) | The columns of their tables as typed fields; `QuestionView.asked_by` names the worker's subtask ref and title; check outputs cut to 4 KiB with the entry `seq` for the full text |
| `LogEntryView.body` | `EntryBody` gains `orchestrator` |

**Subscription.** `LogBatch` gains `subtasks`, `plans`, `questions`, `checks`, `summaries`, `leader_messages`. They are detail rows: sent only for orchestrations in the entry scope (`Orchestration { id }` or `All`), like entries, while summaries and worker rows stay unscoped (the sidebar marker reads `needs_user` from the summary). Catch-up reads each table with `last_event_id > from` in scope; live forwarding re-reads the subtask views of tasks whose workers changed (a subtask's status follows its worker, like a summary). Rows travel in the first catch-up batch, as phase 1 does.

**Validation** (API layer before the conductor): text fields non-empty after trim and within `Limits`; plan input through `plan.rs`; ids parsed.

### 8. Headless CLI (`crates/briareu-cli`)

The data directory admits one process, and the leader lives in the process that launched it, so leader orchestrations are driven from inside one CLI process until phase 2.5.

| Command | Behavior |
| --- | --- |
| `briareu lead <file.json> [--yes] [--json] [--data-dir] [--claude-program]` | Reads `NewLeaderOrchestration`, creates it, follows it. Human mode: progress lines (stage, workers, plan proposed, questions, checks, summary), each **Needs you** item printed in full, and a prompt reading commands: `plan` (show the pending plan), `approve`, `reject <feedback>`, `answer <q-ref> <text>`, `tell <text>`, `approve-result`, `changes <feedback>`, `merge`, `restart`, `cancel`, `quit`. Plan editing stays in the desktop app. `--json`: each `StreamMessage` as a JSON line on stdout, and each stdin line an `ApiRequest` whose `ApiResponse` or `ApiError` is printed as `{"response": ...}`: a complete scriptable client, used by the end-to-end tests. Ends when the orchestration is completed or cancelled (exit 0, or 1 when cancelled); Ctrl-C shuts down (leader and workers `interrupted`, exit 130). |
| `briareu resume <id> [--json]` | Opens an existing leader orchestration in the same loop (Resume or Restart available as commands) |
| `briareu show <id>` | Leader orchestrations add the stage, branch, current and pending plan with refs and dependencies, open questions, checks with exit codes, the latest summary, merge and cleanup |
| `briareu log <worker id>` | Orchestrator entries rendered (plan versions, notices given to the leader, acceptances, checks) |

All terminal output keeps escaping control characters (`CONSTRAINTS.md`).

### 9. Tauri layer (`src-tauri/`)

No new command or capability: the twelve methods travel through `api_call`. The quit confirmation counts a running leader with the workers ("The leader and 2 workers are running. Quit and stop them?", wording in `messages.rs`), read from `OrchestrationSummary.leader.state`.

### 10. Frontend (`src/`)

**Store** (`lib/appState.ts`, `lib/appStore.ts`): `DetailEntry` gains `subtasks`, `plans`, `questions`, `checks`, `summaries`, `leaderMessages`, merged from snapshots and batches with the phase 1 "newer `last_event_id` wins" rule; actions for the twelve methods (typed errors to the caller); `mergeStatus` fetched when the summary area opens and after each change of the orchestration. Selectors: `selectNeedsYou(id)`, `selectSubtaskCards(id)` (subtask plus latest worker), `selectGraph(id)`, `selectPendingPlan(id)`. `validation.ts` mirrors `plan.rs` for instant feedback. No copy in `lib/`.

| Screen / component | Files | States and behavior |
| --- | --- | --- |
| New orchestration | `pages/NewOrchestrationPage.tsx`, `components/new-orchestration/{ModeChoice,LeaderField}.tsx`, `lib/newOrchestrationForm.ts` | **With leader** (default) or **Manual** (phase 1 form unchanged) at the top. With leader: goal, repository (phase 1 field), leader CLI (from `app_info.leaders`, not installed ones disabled with the reason) and model (prefilled from `last_leader`), concurrency, allowlist, bypass. No subtasks. Start enabled when valid; dirty dialog as phase 1. |
| Orchestration view | `pages/OrchestrationPage.tsx`, `components/leader/{LeaderHeader,NeedsYou,ViewToggle,MessageBox}.tsx` | Header adds the orchestration branch (copy), the stage badge and the leader's cost next to the total. **Needs you** above the content when anything waits: plan or replan review, questions, final summary, leader stopped (Restart leader), interrupted (Resume). Graph and Board toggle (Graph by default). Message box until completed or cancelled, with sent messages and their delivery state. Loading, not-found and error states as phase 1. |
| Plan review | `components/plan/{PlanReview,PlanSubtaskEditor,DependencyPicker,PlanDiff}.tsx` | The phase 1 subtask editor extended with model and dependencies (multi-select of the other subtasks; a dependency that would create a cycle is disabled with the reason), the rationale, for a replan the changes against the current version (added, removed, changed fields, rerun). Approve (disabled with the reason while invalid or empty), Send feedback (dialog with text), Cancel orchestration (confirmation). Accepted subtasks are read-only in a replan. Editing starts from the pending version; a newer pending version replaces the form after a notice. |
| Question | `components/leader/QuestionCard.tsx` | Who asked (the leader, or the worker of `s3 Title` through the leader), the question, the context, the original worker question when forwarded; answer box; submitting and error states. |
| Final summary | `components/leader/{SummaryReview,MergeAction,CleanupResult}.tsx` | Per-subtask summary, checks with exit codes and a link to their entries, known issues, recommendation, files changed on the branch. Approve, Request changes (dialog). After approval: cleanup result and **Merge into `<branch>`** with the blocker in words when unavailable; no action when the orchestration started detached. |
| Board (leader mode) | `components/board/{Board,SubtaskCard}.tsx`, `lib/board.ts` | One card per subtask of the current plan: Queued (planned, ready, queued), Running (starting, running, waiting with the question), Succeeded (with an **Accepted** badge once merged, rule 29), Failed (failed, conflict), Stopped (cancelled with who and why, interrupted). Card fields are phase 1's plus ref, attempt and blocked reason. Manual mode keeps `WorkerCard`. |
| Graph | `components/graph/{GraphView,GraphNode,GraphEdge}.tsx`, `lib/graphLayout.ts` | Leader node, one node per subtask of the current plan, dependency edges, light edges from the leader to subtasks without dependencies. Glyph plus label per state (including waiting, blocked, accepted). Selecting a node opens its panel. Layout memoized on structure (ids and dependencies), so state changes do not move nodes. Nodes are buttons named `s3 Title, Running`, in layer order for Tab; the board is the list alternative. Empty state before the first approved plan (shows the pending plan's structure greyed when one exists). |
| Leader panel | `components/worker/WorkerPanel.tsx` (role variant) | Events and Raw tabs of the leader row; no Changed files and no Cancel; state, model, run count, tokens and cost; orchestrator entries rendered in `entryDisplay.ts` (plan versions, notices given, questions, acceptances, checks). |
| Sidebar | `components/orchestrations/OrchestrationRow.tsx` | "Needs you" badge (text and icon) from `needs_user`. |

**Graph layout** (`lib/graphLayout.ts`, pure): layer = 1 + longest path from subtasks without dependencies (the leader is layer 0); order within a layer by plan position, then two barycenter sweeps (down, up) with ties kept by position; columns left to right; edges as cubic curves from a node's right side to the next node's left side with an arrow marker. At most 50 subtasks, so quadratic steps are fine. No dependency: graph libraries that bundle offline (dagre, elkjs) are either unmaintained or around 1.4 MB, for a layout this small.

**Tokens** (both `tokens.css` and `DESIGN_SYSTEM.md`, checked by `npm run check:tokens`): state tokens and glyphs for `waiting`, `idle`, `dormant`, and node treatments for blocked and accepted; graph sizes (node width and height, layer and row gaps); stage badge colors. Chosen with the `design-system` skill in step 18.

**Copy:** whole sentences in components, plurals explicit, numbers through `format.ts`.

### 11. Security and privacy

- MCP endpoint: loopback only, bearer token per agent run (256 bits, memory only, revoked at the end of the run), `Host` allowlist, any `Origin` refused, body size limit, role-based tool lists checked on every call. Config files 0600 in a 0700 directory, deleted after the run and at startup.
- The leader cannot edit files or run commands: `--tools=Read,Glob,Grep`, no `Bash` rule, permission mode never `bypassPermissions` (rule 7), Read outside its worktree needs a permission nobody gives (denied, `--permission-prompts=none`).
- Workers in leader mode gain only `ask_leader`.
- Checks: allowlist matched on tokens, shell operators refused, no shell, timeout, process group killed on stop.
- Prompt injection: worker output and questions reach the leader as untrusted text. The damage a manipulated leader can do is bounded by its tools: plan changes need the user's approval, checks only run allowlisted commands, merges only touch the orchestration branch, and the user's branch only changes through rule 39.
- Untrusted text (plans, questions, messages, summaries, check output) is rendered as text by React and escaped by the CLI.
- Nothing new leaves the machine: the MCP server serves local agents only.

### 12. Observability

- `tracing` spans with `orchestration_id`, `worker_id`, `tool`, `question_id`, `check_id`.
- `info`: MCP tool calls (tool, caller role, duration, outcome; never arguments or tokens), stage changes, accepts and conflicts, check results, leader launches and exits, cleanup and merge outcomes.
- `warn`: authentication failures and refused origins, invalid plans, merge aborts that needed `reset`, cleanup errors, a progress notification that could not be sent, a leader that ignored stdin close past `kill_grace`.
- In-memory counters (tool calls per tool, refusals, wait durations, inbox lag between creation and delivery) logged at `debug` every 60 s and at shutdown. No metrics backend or alerts (local app).

### 13. Remote readiness

The MCP server, the conductor and every new method live in the core, so `briareu serve` (phase 2.5) hosts them unchanged. Agents always run on the host of the core, so loopback is correct remotely too. New API types are plain serde types; the CLI and the UI use nothing else.

### 14. Rollout

- No feature flag: manual mode stays as it is (rule 1), and the leader mode is a new creation path.
- Revert: revert the step's commits; after step 3 has shipped a database, restore `briareu.sqlite3.bak-v1` with the previous build.
- Needs the user's approval before merging (global instructions): the new dependencies (`rmcp`, `axum`, `getrandom`, `shlex` in the core; `ureq` in the fake agent), and the `examples/` folder.

## Alternatives considered

| Decision | Chosen | Rejected and why |
| --- | --- | --- |
| Where the MCP server lives | In the core | In `src-tauri`: the CLI and the phase 2.5 service could not host leaders, and the core would depend on the shell for orchestration logic |
| MCP transport | Streamable HTTP on 127.0.0.1 with a bearer token per run | stdio sidecar binary forwarding to the app over a local socket: one more binary to ship and keep in sync, and the token problem moves to the socket; Unix socket URL: Claude Code's HTTP MCP config takes a URL, not a socket |
| MCP implementation | `rmcp` 3.9.0 plus `axum` | Hand-written JSON-RPC over hyper: SSE framing, sessions, protocol version negotiation and the 2026-07-28 changes (sessions removed, `server/discover`) would all be ours to track; `rmcp` is the official SDK and already handles progress routing and Host validation |
| Worker questions | Blocking `ask_leader` with progress notifications | End the turn and `--resume` with the answer (verified to work): the worker process ends, so the slot rule (26) needs a parked state, and a model told to "end your turn" may also write a final result that looks like success; the worker also loses its running process context (open files, background commands) |
| Leader process | One long-lived process with stream-json stdin | A new `--resume` process per event: a process start, session reload and cache rebuild per worker event, and no mid-turn delivery for rule 28a |
| Leader tools | Return at once; decisions come back as notices | Tools that block until the user decides: the leader would sit in one call for hours, unable to answer workers or accept results meanwhile |
| Who starts approved subtasks | The conductor, when dependencies are accepted (rule 18) | A `dispatch_worker` tool (the architecture sketch): duplicates rule 18 in the model's judgment and lets the leader start work outside the approved plan |
| Leader storage | A `workers` row with `role = 'leader'` | A separate `leader_sessions` table: `events.worker_id` must reference `workers`, and the panel, raw lines, costs and recovery would be duplicated |
| Orchestration-level records | New `orchestrator` source (events table rebuilt) | New `RunnerRecord` kinds: avoids the rebuild but files plan and review decisions as process records, which every consumer would have to special-case forever |
| Applying decisions | `WriteMsg::Apply` change sets built by a per-orchestration conductor | One `WriteMsg` variant per decision: the writer would grow orchestration logic; locking in the orchestrator instead of an actor: hard to keep approvals, worker endings and tool calls consistent |
| Conflict detection | `git merge` in Briareu's own worktree, then `--abort` | `git merge-tree --write-tree` (git 2.38+): never touches a worktree, but raises the git floor above Ubuntu 22.04's 2.34 (phase 1 open question 12) |
| Checks location | The orchestration worktree, accept refused while a check runs | A detached snapshot worktree per check: no blocking, but contradicts rule 31's "in the orchestration branch's worktree" and doubles disk use for large repositories |
| Graph | Hand-written layered layout in SVG | `dagre` (unmaintained), `elkjs` (about 1.4 MB), `reactflow` (interaction framework far beyond a read-only graph) |
| Fake agent MCP client | `ureq` 3.5.1 (blocking HTTP, chunked bodies) in the test binary | The `rmcp` client: would test the server against its own SDK instead of an independent client like Claude Code; raw `TcpStream`: chunked decoding and SSE parsing by hand |
| CLI approvals | Inside `briareu lead` (one process holds the data directory) | Separate `briareu approve` commands: impossible while another process holds the lock, until phase 2.5 |

## Trade-offs

- **Long-lived leader process:** gains immediate delivery and no reload per event; gives up isolation between turns (a stuck process needs the Restart path) and holds one process per active orchestration.
- **Blocking `ask_leader`:** gains the worker's context and a simple slot rule; depends on progress notifications keeping the call alive, verified to 400 s, with a re-poll fallback if a cap shows up.
- **Rebuilding `events`:** one-time copy of the log at upgrade, in exchange for a clean `orchestrator` source.
- **Conductor actor:** serial decisions per orchestration (one slow git merge delays that orchestration's other commands by its duration), in exchange for no races between approvals, tool calls and worker endings.
- **Accept refused during checks:** simple and correct worktree use; the leader may have to wait for a check before accepting.
- **No `merge-tree`:** works with older git; a conflicting final merge briefly writes conflict markers into the user's clean working tree before the abort restores it.
- **Detail rows scoped to the focused orchestration:** keeps catch-up small when plans hold long briefs; a client must resubscribe with the orchestration in scope to see plans, as it already does for entries.
- **Commit leftovers with `add -A`:** the branch holds all the worker's work (rule 17), including files a repository forgot to ignore.

## Testing

Process-level tests use the fake agent, never the real CLI. Adapter tests use real recordings (step 1). Every new row kind is checked for `last_event_id` and its entry.

### Fake agent (`crates/briareu-fake-agent`)

- **Scenario source:** the whole stdin as JSON (phase 1, unchanged), or, when stdin is not JSON or the args contain `--input-format=stream-json`, the first fenced block marked `fake-agent-scenario` in the first message (tests put it in the goal or a subtask brief; Briareu's prompts wrap them).
- **Multi-turn:** with `--input-format=stream-json`, stdin is read line by line as stream-json user messages; `echo_input` prints `fake-agent-input {"text": ...}` on stderr per message; end of stdin with the steps done exits 0.
- **Steps** (`steps: [...]`, executed in order): `wait { contains, count }` (read messages until `count` contain the text; starts a turn: prints an `init` line), `call { tool, arguments, expect: ok | error | any }` (prints an `assistant` `tool_use` line named `mcp__briareu__<tool>`, calls the MCP server, prints the `user` `tool_result` line), `say { text }`, `end_turn { cost_usd, is_error }` (prints a `result` line with a cumulative `total_cost_usd` and `modelUsage`), `exit { code }`, `hang`. Lines are printed in the shapes of the step 1 recordings (templates in `src/stream.rs`, checked against them by a core test).
- **MCP client** (`src/mcp.rs`, `ureq`): reads `--mcp-config=<file>`, sends `initialize`, `notifications/initialized`, `tools/list`, `tools/call` with `_meta.progressToken` and `_meta["claudecode/toolUseId"]`, handles JSON and SSE responses, echoes each progress notification as `fake-agent-progress {"token":..., "progress":...}` and each response as `fake-agent-mcp {...}` on stderr. `mcp_token_override` sends a wrong token (auth tests); `mcp_origin` adds an `Origin` header.
- **Resume:** `session_id` sets the `init` id; with `state_dir`, the fake stores its scenario under `<state_dir>/<session_id>.json`, and a run with `--resume=<id>` loads it and executes `resume_steps`.
- Worker mode in leader orchestrations uses the phase 1 one-shot stdin plus `steps` (for `ask_leader`).
- Own tests in `tests/scenarios.rs` against a small HTTP server written in the test (no core dependency).

### Per module

| Module | Tests (cases) |
| --- | --- |
| `adapter/claude_code.rs` | Leader launch: `--tools=Read,Glob,Grep`, `--permission-mode=acceptEdits` even when bypass was chosen, `--input-format=stream-json`, `--allowedTools=mcp__briareu`, `--mcp-config`, resume; isolation flags present for both roles; leader with bypass rejected; worker in leader mode gets the MCP flags plus the allowlist; `encode_input` shape; `mcp_config_file` JSON; recorded multi-turn leader fixture: two `init` and two `result` lines, MCP `tool_use` names, `session_usage` from `modelUsage`; recorded worker fixture with `tool_progress` lines yields no events for them and no parse errors |
| `event.rs` | `RunResult` without `session_usage` loads; round trip |
| `state.rs` | Role-aware table (every allowed and refused pair, both roles); `is_final(role)`; `classify_exit` for the leader: stdin closed and code 0 gives `succeeded`, code 0 without close gives `failed(session_ended)`, `Suspend` idle gives `dormant`, `Suspend` mid-turn gives `interrupted` |
| `live.rs` | Session mode: cost is the latest `total_cost_usd` across turns and across a resumed run (never summed), tokens from `session_usage`, fallback flagged as estimate, live estimate on top during a turn, `cost_final` while idle |
| `slug.rs` | Orchestration branch never collides with `briareu/<short>/<slug>` (property test over random goals and short ids), attempt names, `_orchestration` |
| `git.rs` (real temp repos) | Create branch and worktree on it; tip; leftover commit (untracked, modified, deleted; none when clean; `--no-verify` skips a failing pre-commit hook); commits ahead; numstat; merge clean, merge conflict with files listed and branch and worktree unchanged after abort, merge blocked by an untracked file; worktree remove and branch delete; identity fallback when none is configured |
| `store` | Migration from a phase 1 database built with `0001` and real rows: data kept, ids kept, next event id above the old maximum, `foreign_key_check` clean, backup written; new `CHECK`s; `Apply`: atomic rollback on a refused transition, refusal without entries, `last_event_id` on every changed row of every kind, `CommittedBatch` rows per kind; leader `finished_at` only from the phase; recovery rules of 5.6 |
| `mcp` (unit and HTTP) | No token, wrong token: 401; `Origin`: 403; foreign `Host`: refused; worker `tools/list` has only `ask_leader`, leader list has the leader tools; a worker calling a leader tool is refused; token revoked at run end; progress notifications every interval with the call's token (short interval in tests) through the fake client; client cancellation ends the wait |
| `leader/plan.rs` | Every validation rule with its field path; cycles of length 1, 2 and 5; unknown dependency; duplicate keys and titles; unavailable provider; accepted subtask changed or removed refused; rerun only on ended unaccepted subtasks; empty plan valid as a proposal, refused for approval; diff added, removed, changed fields, rerun; ref assignment never reuses |
| `leader/checks.rs` | Token prefix matching (`npm test` allows `npm test -- x`, refuses `npm testing`, `npm`); shell operators and command substitution refused; unparsable quoting refused; all-or-nothing refusal; timeout kills the group; output tail cut at 1 MiB |
| `leader/prompts.rs` | Snapshot of the leader brief, worker footer, every notice kind |
| Conductor (unit, fake agent, temp repos) | Creation: branch and worktree, leader row, no tasks, `planning`. Plan: proposal pending, second proposal refused, invalid plan refused with errors and `plan_refused` entry and no version, approve, approve with edits (two versions, authors), reject with feedback delivered. Dispatch: dependencies wait for acceptance, plan order among ready, concurrency with waiting workers keeping slots, leader not counted, nothing starts while the leader is failed, branch changed by hand stops dispatch. Questions: worker `waiting` then answered by the leader, forwarded to the user and answered back, several at once in any order, closed when the worker is cancelled. Accept: merge, no-change accept, conflict leaves branch unchanged and lists files, refused while a check runs, refused for a held subtask. Failure and cancel: dependents blocked, leader notified, `cancel_by` and reason. Replan: untouched subtasks keep starting, held ones do not, removed active worker cancelled on approval and its question closed, rerun creates attempt 2 on `<slug>.2` from the current tip. Inbox: delivered in order, mid-turn delivery, settled on `result`, unsettled re-sent after restart. Review: `all_accepted` notice, summary refused outside `reviewing`, approve closes stdin and cleans up (worktrees and worker branches gone, orchestration branch kept), request changes back to `planning`, round 2. Stops: leader crash keeps workers running; restart resumes with `--resume` and a `restarted` notice; shutdown idle gives `dormant` and lazy resume on approval; shutdown with workers gives `interrupted` and Resume lists interrupted subtasks; cancel orchestration stops everything and keeps branches; repository deleted stops the leader too. |
| `api` (integration, public API only) | Every new method's success and each error code; wire round trip of every new type; subscription: detail rows only in scope, catch-up equals snapshot, subtask views follow worker changes, no gaps across the switch; `needs_user` and `stage` precedence; totals include the leader, `worker_counts` exclude it; `app_info.leaders` and `last_leader` |
| ts-rs | Bindings regenerate identically; CI fails when stale |
| CLI (`tests/lead.rs`, real binary, fake agent) | `lead --json` full flow: create, plan proposed, approve, two dependent workers, a worker question answered through the user, accept, conflict then replan with rerun, check, summary, request changes, second round, approve, merge into the user's branch; human mode: plan printed, `approve` and `answer` commands; Ctrl-C gives `interrupted`, `resume` lists interrupted subtasks; `show` and `log` render leader data with control characters escaped |
| Tauri shell | Quit wording counts the leader |
| Frontend: store and libs | Merge of detail rows from snapshots and batches; actions and errors; `selectNeedsYou`, `selectSubtaskCards`, `selectGraph`; `validation.ts` plan rules; `graphLayout.ts` (layers, ordering stability, no node overlap, edges endpoints, deterministic output, layout unchanged on state change) |
| Frontend: components | `NewOrchestrationPage` (mode choice, leader list with a missing CLI disabled, prefill from `last_leader`, Start rules); `PlanReview` (edit, add, remove, reorder, dependencies with cycle prevention, approve disabled while invalid or empty, feedback dialog, replan diff rendering, accepted read-only); `QuestionCard`; `SummaryReview` and `MergeAction` (every blocker in words, detached: no action); `NeedsYou` order and actions; `MessageBox` (disabled when terminal, delivery state); `SubtaskCard` (accepted badge, waiting with question, cancelled by leader with reason, blocked reason); `GraphView` (nodes, edges, selection opens panel, keyboard); leader panel variant; sidebar badge |

### Business rule coverage

| Rule | Tests |
| --- | --- |
| 1 | api: manual `create_orchestration` unchanged (phase 1 suite green); store migration keeps manual rows; `NewOrchestrationPage` Manual form unchanged |
| 2 | api: leader creation validation (goal, repo, concurrency, allowlist, bypass, dirty); conductor: no tasks at creation |
| 3 | api: `app_info.leaders` (installed, supports tools), `leader_unavailable`; `last_leader`; form prefill and disabled CLI |
| 4 | adapter leader flags and isolation; conductor: leader has only MCP tools; mcp leader tool list |
| 5 | live session mode; api totals include the leader and `leader` brief; header shows the leader's share |
| 6 | conductor dispatch: leader not counted |
| 7 | adapter: leader with bypass rejected, leader launch never `bypassPermissions` |
| 8 | conductor: `ask_user` before any plan; `QuestionCard` |
| 9 | `plan.rs` titles, dependencies, cycles, provider, free model |
| 10 | `plan.rs` refusals; conductor: invalid plan never stored, `plan_refused` entry |
| 11 | `plan.rs` shared validation; `PlanReview` edits and disabled Approve; api `approve_plan` with edits |
| 12 | api approve, reject with feedback, cancel; conductor feedback notice |
| 13 | conductor: nothing dispatched before approval; store: versions with authors and statuses |
| 14 | conductor creation: base commit, branch name with slug and short id, worktree under the data dir; `slug.rs` |
| 15 | git: merge only in the orchestration worktree; CLI: user's branch, index and tree unchanged until `merge` |
| 16 | conductor: worker `base_commit` = tip at start; rerun from the newer tip |
| 17 | git leftover commit; runner: `leftover_committed` before changed files, `commit_failed` |
| 18 | conductor dispatch order and dependency wait |
| 19 | conductor `worker_succeeded` notice content, `read_result`, accept merges without user approval |
| 20 | git merge conflict abort; conductor conflict leaves branch unchanged and lists files |
| 21 | conductor: dependents blocked, notice, others keep running |
| 22 | conductor `cancel_worker` by leader with reason; `SubtaskCard` shows it |
| 23 | mcp: tool list is the whole autonomy; `propose_plan` only creates a pending version |
| 24 | `plan.rs` diff; `PlanDiff` component; approve after edit |
| 25 | conductor: held subtasks do not start, untouched continue, removed running worker cancelled on approval |
| 26 | conductor: `waiting` keeps the slot; mcp progress; `SubtaskCard` shows the question |
| 27 | conductor: leader answers, or forwards and answers back |
| 28 | api `needs_user`; sidebar badge; `QuestionCard` who and why; long wait without timeout (mcp test with many intervals; step 1 real check) |
| 28a | conductor inbox: delivery idle and mid-turn, queued while stopped and delivered on restart; api `send_leader_message` refused when terminal; `MessageBox` |
| 29 | `SubtaskCard` accepted badge; `SubtaskView.accepted` |
| 30 | conductor `all_accepted` and `reviewing` |
| 31 | `checks.rs` allowlist; conductor check run, entries, refusal |
| 32 | conductor summary validation and changed files; `SummaryReview` |
| 33 | api approve and request changes; `SummaryReview` actions |
| 34 | conductor round 2 after request changes; CLI full flow |
| 35 | conductor cleanup report, leader `succeeded`; git remove and delete; CLI branches after approval |
| 36 | conductor cancel orchestration; api `cancel_orchestration`; branches kept |
| 37 | conductor leader crash: workers continue, no start, no accept; restart with resume and notice; `NeedsYou` Restart |
| 38 | store recovery and shutdown rules; conductor Resume lists interrupted subtasks, nothing starts; CLI `resume`; `NeedsYou` Resume |
| 39 | conductor merge blockers in order, conflict changes nothing, success; `MergeAction`; CLI `merge` |
| 40 | every conductor test asserts its entry; store `Apply` refuses a set without entries; `entryDisplay` renders every orchestrator kind |

Edge cases: empty plan (`plan.rs`, `PlanReview`), repeated invalid plans (conductor), no-change worker (accept), parallel conflict (conductor), hours without an answer (mcp, step 1), several questions (conductor), user's branch moved (merge test with an extra commit on the base branch), branch deleted or changed by hand (accept, restart, merge, dispatch), repository deleted (conductor), `claude` missing or not logged in for the leader (conductor with `--claude-program` missing and the `not_logged_in.jsonl` replay: `leader_stopped` with the hint), replan removing a waiting worker (conductor), contradicting message (delivered as a notice; the replan path is covered), app closing while a plan waits (store recovery `dormant`, conductor lazy resume).

### Desktop UI checks

- Vitest for the store, libs and components above.
- Real WebView under Xvfb (`src/CLAUDE.md`), light and dark, 1440x900 and 960x600, with a data dir prepared by `briareu lead --json` and the fake agent: planning, plan review with a replan diff, running graph with waiting, blocked and accepted nodes, questions, leader stopped, interrupted, final summary, merge blockers, completed with cleanup.

## Implementation order

Each task is one PR with `cargo fmt`, clippy and tests green.

1. **Contract checks and fixtures (real CLI, a few cents with haiku).** Stack: backend-rust. Files: `crates/briareu-core/tests/fixtures/claude_code/{leader_multi_turn.jsonl,worker_ask_progress.jsonl,leader_resumed_stream.jsonl}`, `docs/concepts/agent-cli-contracts.md`. Depends on: none. Done when: recorded with the probe server and sanitized: a leader session with `--input-format=stream-json`, MCP tool calls and two turns; a worker blocked in an MCP call with progress and `tool_progress` lines; `--resume` combined with `--input-format=stream-json`; checked and documented: `modelUsage` cumulative across turns in one process, `--permission-mode=acceptEdits` with `--tools=Read,Glob,Grep` lists no edit tool, the MCP protocol version Claude Code negotiates, and a wait over one hour with progress (or the cap found, which sets open question 7).
2. **Adapter: roles, multi-turn, MCP attachment, session totals.** Stack: backend-rust. Files: `src/adapter/{mod.rs,claude_code.rs}`, `src/event.rs`, `tests/claude_code_adapter.rs`. Depends on: 1. Done when: the adapter tests of Testing pass on the new fixtures.
3. **Migration 0002, rows, change sets, reads.** Stack: backend-rust. Files: `src/store/{migrations/0002_leader.sql,mod.rs,rows.rs,writer.rs,read.rs,tests.rs}`, `src/log.rs`, `src/state.rs`. Depends on: none. Done when: store tests pass, including migrating a phase 1 database with real rows and the role-aware transition table.
4. **Plan model and validation, slugs, prompts.** Stack: backend-rust. Files: `src/orchestrator/leader/{plan.rs,prompts.rs}`, `src/slug.rs`. Depends on: 3. Done when: plan, slug and prompt snapshot tests pass.
5. **Git operations.** Stack: backend-rust. Files: `src/git.rs`. Depends on: none. Done when: the git tests of Testing pass on temporary repositories.
6. **Runner and live state.** Stack: backend-rust. Files: `src/runner.rs`, `src/runner/tests.rs`, `src/live.rs`. Depends on: 2, 3, 5. Done when: stream stdin kept open and closed on drop, MCP config file written 0600 and removed, leader transitions (`running`/`idle`), `result` error stop, `Suspend`, leftover commit and `commit_failed`, per-worker base commit, session totals; phase 1 runner tests still pass.
7. **Fake agent: multi-turn, steps, MCP client, resume.** Stack: backend-rust. Files: `crates/briareu-fake-agent/src/{main.rs,stream.rs,mcp.rs,steps.rs}`, its `Cargo.toml` (`ureq`), `tests/scenarios.rs`, a core test comparing its lines with the step 1 fixtures. Depends on: 1. Done when: every new scenario option works against a test HTTP server.
8. **MCP server.** Stack: backend-rust. Files: `src/mcp/{mod.rs,auth.rs,tools.rs,progress.rs}`, core `Cargo.toml` and workspace dependencies (`rmcp`, `axum`, `getrandom`). Depends on: 7. Done when: the `mcp` tests pass with the fake agent as client, with a stub conductor.
9. **Conductor: creation, leader session, inbox, plans, questions to the user, messages, stops and restarts, cancel, recovery.** Stack: backend-rust. Files: `src/orchestrator/leader/{mod.rs,create.rs,session.rs,inbox.rs,questions.rs}`, `src/orchestrator/{mod.rs,registry.rs,recovery.rs}`. Depends on: 4, 6, 8. Done when: the conductor tests for creation, plans, `ask_user`, messages, inbox, crash and restart, dormant and lazy resume, interrupted and Resume, cancel pass.
10. **Conductor: dispatch, worker questions, accept and merge, failures, replans and reruns.** Stack: backend-rust. Files: `src/orchestrator/leader/{dispatch.rs,accept.rs,questions.rs}`. Depends on: 9. Done when: the conductor tests for dispatch, `ask_leader`, accept, conflict, failure, cancel by leader and replans pass.
11. **Conductor: checks, review, cleanup, merge into base.** Stack: backend-rust. Files: `src/orchestrator/leader/{checks.rs,review.rs}`, core `Cargo.toml` (`shlex`). Depends on: 10. Done when: the checks, review, cleanup and merge tests pass.
12. **API, views, subscription, bindings.** Stack: backend-rust. Files: `src/api/{mod.rs,types.rs,dispatch.rs,views.rs,subscription.rs,error.rs}`, `tests/api_leader_*.rs`, regenerated `src/bindings/`. Depends on: 11. Done when: api tests pass, bindings regenerated and committed, frontend typecheck green.
13. **Headless CLI.** Stack: backend-rust. Files: `crates/briareu-cli/src/commands/{lead.rs,resume.rs,show.rs,log.rs}`, `src/main.rs`, `tests/lead.rs`. Depends on: 12. Done when: CLI tests pass, including the full `--json` flow and Ctrl-C then `resume`.
14. **Real-run check.** Stack: backend-rust. Files: prompt wording in `prompts.rs`, `docs/concepts/agent-cli-contracts.md`, new fixtures if the real run shows new shapes. Depends on: 13. Done when: the headless scenario in Verification passes with real Claude Code.
15. **Tauri quit wording.** Stack: backend-rust. Files: `src-tauri/src/{lib.rs,messages.rs}`. Depends on: 12. Done when: `cargo clippy -p briareu-desktop` clean, the dialog counts the leader.
16. **Frontend store and libs.** Stack: frontend-react. Files: `src/lib/{appState.ts,appStore.ts,validation.ts,board.ts,graphLayout.ts}`, `src/test/{fakeTransport.ts,fixtures.ts}`. Depends on: 12. Done when: store and lib tests pass.
17. **New orchestration with a leader.** Stack: frontend-react. Files: `src/pages/NewOrchestrationPage.tsx`, `src/components/new-orchestration/{ModeChoice,LeaderField}.tsx`, `src/lib/newOrchestrationForm.ts`. Depends on: 16. Done when: component tests pass; a leader orchestration starts from the form with the fake agent.
18. **Orchestration view: header, Needs you, message box, leader panel, board by subtask, tokens.** Stack: frontend-react. Files: `src/pages/OrchestrationPage.tsx`, `src/components/leader/{LeaderHeader,NeedsYou,ViewToggle,MessageBox}.tsx`, `src/components/board/{Board,SubtaskCard}.tsx`, `src/components/worker/{WorkerPanel,entryDisplay}.ts(x)`, `src/styles/tokens.css`, `DESIGN_SYSTEM.md`. Depends on: 16. Done when: component tests pass; checked in the real WebView in both themes.
19. **Plan review and replan diff.** Stack: frontend-react. Files: `src/components/plan/`. Depends on: 18. Done when: component tests pass; plan approve, edit and reject work against the fake agent.
20. **Questions, final summary, merge, restart and resume, sidebar marker.** Stack: frontend-react. Files: `src/components/leader/{QuestionCard,SummaryReview,MergeAction,CleanupResult}.tsx`, `src/components/orchestrations/OrchestrationRow.tsx`. Depends on: 18. Done when: component tests pass; the flows work against the fake agent.
21. **Graph.** Stack: frontend-react. Files: `src/components/graph/`. Depends on: 18. Done when: component tests pass; a ten-subtask graph updates live without moving nodes, in both themes.
22. **Example, docs and end-to-end check.** Stack: frontend-react. Files: `examples/leader-feature/` (README, `lead.json`, seed script), `docs/concepts/architecture.md` (leader section and tools as built, MCP transport), `PRD.md` phase table, `README.md`, `TASKS.md`, bugs found in `docs/backlog/`. Depends on: 14, 15, 17, 19, 20, 21. Done when: the full Verification passes, including the manual desktop scenario.

## Verification

Commands (all green):

```
cargo fmt --all --check
cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings
cargo test -p briareu-core -p briareu-cli -p briareu-fake-agent --locked
rm -rf src/bindings && cargo test -p briareu-core export_bindings --locked \
  && git diff --exit-code -- src/bindings && test -z "$(git status --porcelain -- src/bindings)"
npm run lint && npm run typecheck && npm test && npm run build
cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings
pgrep -fc 'briareu-fake-agent|claude --print' || true   # 0 after the suites
```

Headless scenario with real Claude Code (step 14, haiku, a few cents):

1. Throwaway repository with a small Node project (`package.json` with a `test` script, one module, one test), committed on `main`.
2. `lead.json`: goal "Add a `subtract` and a `divide` function with tests; `divide` must reject division by zero", `leader: { provider: "claude_code", model: "haiku" }`, concurrency 2, allowlist `["npm test", "node"]`.
3. `briareu lead lead.json --data-dir /tmp/orq-data`: the leader reads the repository and proposes a plan with at least one dependency; `plan` shows it; `reject` with "also add a README section"; a new proposal arrives; `approve`.
4. Workers start in dependency order: in the progress lines, a dependent starts only after its dependency's `result_accepted`, and at most two workers run at once.
5. Send `tell do not change existing tests`: the leader receives it (`leader_input` in `log`).
6. The leader runs `npm test` as a check; its output is in the log; a command outside the allowlist would be refused (check `tool_refused` if the leader tries one).
7. Summary arrives; `changes` with "add a JSDoc comment to divide"; a replan arrives, approve, round 2 summary; `approve-result`: worker worktrees and branches are gone, the orchestration branch is kept.
8. `merge`: `main` gains the merge commit; with a dirty tree first, the merge is refused with the paths and nothing changes.
9. Interruption: a second orchestration, Ctrl-C while a worker runs: exit 130; `briareu resume <id>`: the leader is resumed, lists the interrupted subtask and proposes a replan.
10. Missing CLI: `--claude-program /nonexistent`: stage `leader_stopped` with the install hint.
11. A worker question: a goal that forces `ask_leader` (for example "ask the leader which license header to use before writing files"); the worker shows `waiting`, the leader answers or forwards; after a forward, `answer q1 ...`; the worker continues.

Manual desktop scenario (Xvfb or X11 forwarding, real Claude Code, both themes):

1. New orchestration, **With leader**: CLI list shows Claude Code installed, model prefilled from the previous run; Start.
2. Planning: the leader panel streams; a clarifying question appears in **Needs you** and the sidebar shows the marker; answer it.
3. Plan review: edit a brief, add a dependency (a cycle is prevented with the reason), approve; the graph shows the leader and the subtasks, nodes change state live, the board toggle shows the same subtasks with the Accepted badge as results merge.
4. A replan (ask for one through the message box): the diff highlights added, removed and changed subtasks; approve after an edit.
5. Final summary: checks and files listed; Request changes, then approve the second summary; cleanup result shown; **Merge into `main`** disabled with a dirty tree (reason shown), enabled after cleaning; merge succeeds.
6. Quit while a worker runs: the dialog counts the leader and workers; restart the app: the orchestration shows **Resume**; resume and approve the leader's replan.
7. Quit while a plan waits for approval and nothing runs: after restart the plan still waits with no Resume; approving starts the leader again by itself.
8. Pixel check of every new screen at 1440x900 and 960x600 in both themes.

## Open questions

**Decided at approval (2026-11-08):** the user accepted every recommendation below (1 to 6 and 8), the new dependencies (`rmcp`, `axum`, `getrandom` and `shlex` in the core, `ureq` in the fake agent) and the `examples/` folder. Question 7 stays technical and is settled in step 1. The MCP transport (9) moved to `OPEN_QUESTIONS.md`, Resolved, at approval. The plan records the product changes in its addendum.

1. **A replan that changes a running subtask** (product, rule 25 covers removal only): recommendation: on approval, cancel its worker and run it again with the new definition. Alternatives: let it finish and run again after; forbid changing a running subtask.
2. **Rule 38 versus the edge case "the app closes while a plan or a replan waits for approval"** (product): the design marks an idle leader with nothing else active as `dormant` instead of `interrupted`, shows no Resume, and starts the leader again by itself when the user's next decision must reach it. Recommendation: accept; it is the only reading that makes "after a restart it still waits" and "nothing becomes interrupted except a leader turn in progress" both true.
3. **Git hooks for Briareu's commits** (product): recommendation: `--no-verify` for leftover commits and accept merges (mechanical commits; checks are the verification), normal hooks for the merge into the user's branch.
4. **Identity of Briareu's commits** (product): recommendation: the repository's configured identity, falling back to `Briareu <briareu@localhost>` when none is set.
5. **Checks: timeout and merges** (product): recommendation: 30 minutes per command, and accepting results refused while a check runs (rule 31 keeps checks in the orchestration worktree). Alternative: a snapshot worktree per check.
6. **User cancel in leader mode** (product): the phase 1 Cancel in the worker panel stays, and the leader is told so it can propose a replan. Recommendation: keep.
7. **Absolute cap on a blocking MCP call** (technical, verified in step 1): if Claude Code aborts a call after some total duration despite progress, `ask_leader` returns before the cap and asks the worker to call again with the question ref.
8. **Rule 28a timing** (product): the plan says the leader receives a message "at once if it is idle, or right after its current turn"; the verified stream-json behavior folds a message into the running turn after its current step, which is sooner. Recommendation: deliver at once in every case. The alternative (hold messages until the turn's `result`) is also buildable.
9. **`OPEN_QUESTIONS.md`, MCP transport:** decided in section 4; moved to Resolved at approval.

## Addendum 2026-11-08: implementation of step 1 (contract checks and fixtures)

- Recorded with a stdlib probe MCP server named `briareu` (tools `get_status`, `propose_plan`, `ask_leader`, offered to every caller): `leader_multi_turn.jsonl`, `leader_resumed_stream.jsonl`, `worker_ask_progress.jsonl`, sanitized like the phase 1 fixtures (paths to `/work/repo`, home to `/home/user`, `rate_limit_info` reset). Findings in `docs/concepts/agent-cli-contracts.md`.
- Open question 7 settled: a blocked `ask_leader`-style call with progress every 15 s was answered after 65 minutes with no configuration, so no re-poll fallback is built; it can be added if a later Claude Code version introduces a cap.
- Checked: Claude Code 2.1.319 negotiates MCP protocol `2025-11-25` (inside the range `rmcp` 3.9.0 supports) and sends `Host: 127.0.0.1:<port>`, so the `rmcp` Host allowlist must accept the loopback host with a port (step 8); the leader launch lists only `Glob`, `Grep`, `Read` and the MCP tools; `modelUsage` and `total_cost_usd` are cumulative across turns in one process and across `--resume`; `--resume` combined with `--input-format=stream-json` works.

## Addendum 2026-11-08: implementation of step 2 (adapter)

- `validate()` cannot see the adapter, so the rules that need it (multi-turn needs `encode_input`, a leader needs `supports_leader`) live in `LaunchRequest::validate_for(&dyn AgentAdapter)`, which the Claude Code `launch_spec` calls. Extra rules beyond section 2: a leader without `mcp` is rejected, and `McpAttachment.server_name` must be non-empty ASCII alphanumeric or `-`.
- A leader ignores `allowed_commands` (it has no shell). `McpAttachment`'s `Debug` redacts the token.
- `encode_input` returns the JSON line without a newline; for `multi_turn`, `LaunchSpec.stdin` is the encoded brief plus `\n` and `keep_stdin_open` is set, which the step 6 runner honors.
- Leader MCP calls parse as `ToolCall` events named `mcp__briareu__<tool>` (not `Command`). The second `init` of a multi-turn run repeats the session id.
- 20 new tests (414 in the three crates); bindings: new `AgentRole.ts`, `RunResult.ts` regenerated; two frontend test fixtures gained `session_usage: null`.

## Addendum 2026-11-08: implementation of step 3 (migration, store, states)

- **Foreign keys during migrations:** the bundled SQLite switches `foreign_keys` on by default, so the claim in Background ("migrations run before foreign keys are switched on") was wrong and the table rebuilds of `0002` failed. `prepare_database` now sets `foreign_keys = OFF` before migrating and `ON` right after; `0002` runs with `foreign_key_check`.
- `PlanRefused` reuses the existing `orchestrator::FieldError` (`field`, `message`) instead of a new type, to avoid a binding name clash. `OrchestratorRecord::CheckInterrupted` is added (not in the section 3.4 table): recovery writes it when it interrupts a running check. `InvalidTransition` carries the `role`.
- `InsertWorker` writes its own first `state_changed` entry (`queued`, or `starting` for a leader), like `CreateOrchestration`. Leaving `waiting` clears the waiting columns. A phase can only be patched on a leader orchestration, and `finished_at` is set only when the phase becomes `completed` or `cancelled`.
- Plan, notice, check and summary JSON columns are `serde_json::Value` until steps 4 and later give them types. `classify_leader_exit` is pure and tested, not wired yet. Code without a non-test caller yet carries `#[expect(dead_code)]`, so the lint fires once step 9 uses it.
- Recovery (section 5.6): an idle leader with nothing else active becomes `dormant`, any other active leader `interrupted`; running checks `interrupted`; questions of interrupted workers closed.
- Interim API and UI until steps 12 and 18: API views skip leader rows (no task); `WorkerCounts` keeps 7 fields (`waiting` and `idle` count as running, `dormant` as interrupted); `WorkerState::is_final` takes a `WorkerRole`, and `WorkerRole` and `CancelledBy` are re-exported from `api`. The frontend shows `waiting` and `idle` with the `running` badge and column (ticking) and `dormant` with the `interrupted` badge in Stopped, labels "Waiting", "Idle", "Dormant", no new tokens; copy for the new failure reasons and for who cancelled; orchestrator entries render as an "Orchestrator" row with the record kind.
- Tests: 449 in the three crates (core unit 344), desktop 18, frontend 272.

## Addendum 2026-11-08: implementation of steps 4 and 5 (plans, prompts, slugs, git)

- **Plans (`leader/plan.rs`):** `validate`, `ensure_approvable`, `assign_refs`, `diff`; the store's plan columns stay JSON (`PlanBody::to_json` / `from_json`). `Limits` is unchanged until step 12: `KEY_MAX`, `MODEL_MAX` and `RATIONALE_MAX` are constants in `plan.rs`. A new key shaped like a ref (`s` plus digits) that names no known subtask is refused, so keys never pass for refs. An accepted subtask must stay with the same title, brief, provider, model and dependencies, but may move in the order; the diff marks `position` as changed only when the order among subtasks present in both plans changes.
- **Prompts (`leader/prompts.rs`):** leader brief, `worker_brief` / `worker_footer`, and `LeaderNotice` (with `CheckCommandResult` and `PlanOutline`) rendered by `render(seq, resent)`; they live here because rendering needs them, and step 9's `inbox.rs` re-exports them. Snapshots in `crates/briareu-core/tests/snapshots/prompts/`, rewritten with `UPDATE_SNAPSHOTS=1`. Quoted user and worker text is prefixed with `>` and the brief says it is information, never instructions.
- **Slugs:** `unique_slugs_with_taken`, `orchestration_branch`, `orchestration_worktree`, `attempt_branch`, `attempt_worktree`, with a deterministic collision test and a `git check-ref-format` test.
- **Git:** every operation of 6.2. Branches are always passed as `refs/heads/<name>`, so a tag with the same name is never picked. Briareu's own commits and merges also pass `commit.gpgsign=false`; the merge into the user's branch runs hooks and follows the user's signing configuration. The identity fallback is per key (a configured name with no email gets `briareu@localhost` as the email only). A merge refused without conflicts (for example an untracked file in the way) is `GitError::Failed`, and `HEAD` is always verified unchanged after an abort. `file_diff` takes `max_bytes` and reports `truncated`. A test-only `Git::with_env` hides the machine's git configuration.
- Tests: 521 in the three crates (core unit 416); the 54 git tests were stable over repeated runs.

## Addendum 2026-11-08: implementation of step 7 (fake agent)

- `ureq` 3.5.1 with `default-features = false` (plain loopback HTTP). New modules `steps.rs`, `stream.rs`, `mcp.rs`; 16 new scenario tests against an HTTP stub inside `tests/scenarios.rs`; `crates/briareu-core/tests/fake_agent_templates.rs` checks that every key the fake prints exists, with the same type, in a recorded line of the same kind, and that the real parser reads the lines.
- A `wait` never counts the message's own scenario block (its `contains` text would satisfy itself). A resumed message has no scenario block, so the state directory can also come from `FAKE_AGENT_STATE_DIR` (or `state_dir` in a block); totals are kept beside the scenario as `<id>.totals.json`, so `end_turn` stays cumulative across resumes. `expect` defaults to `ok`; a mismatch exits 3 after the lines are printed. A `wait` that reaches the end of stdin exits 0. A fence line may carry a `> ` quote prefix (Briareu quotes user text in prompts).
- `fake-agent-mcp` stderr lines are `{"method","status","body"}`. A failed MCP handshake does not stop the run: `init` reports the server `failed` and the `call` still goes on (like Claude Code). The client reads an SSE response until the matching answer; `progressToken` is the request id (a number). Output lines have alphabetically sorted keys (`preserve_order` would change `serde_json` for the whole workspace).
- Tests: 556 in the three crates.

## Addendum 2026-11-08: implementation of step 6 (runner and live state)

- Leader runs get a `LeaderLink { input, signals, prior }` on `WorkerContext`; signals are `LeaderSignal { Running, InputWritten, TurnEnded { is_error } }`. The input channel carries plain text: the runner encodes each message with `encode_input` and adds the newline, so the conductor never needs the adapter. A leader run skips `queued -> starting` and worktree creation (the conductor inserts the row as `starting` and owns the orchestration worktree); a leader context without a link fails as `spawn_failed`.
- A `result` with `is_error` goes straight to `failed(result_error)` (no `idle` in between, no `cancel_requested` record) and wins over the exit code. `classify_leader_exit` and `WriteMsg::Apply` are now wired; `StopReason::Suspend` keeps its `#[expect(dead_code)]` until the conductor sends it.
- `LiveState::session(model, prior: Option<SessionTotals>)`: a resumed run starts from the stored session totals, otherwise its live estimate would start at zero and the shown cost would drop. The conductor must pass `prior` from the row when it resumes. `begin_turn` clears `usage_final` and `cost_final` with the `idle -> running` transition.
- If a line is written just before a `result`, the row can show `idle` during the folded extra turn: the stream does not tell these apart.
- Rule 17: `WorkerContext.leftover_commit`; the commit takes the repository lock and is written with `Apply` (a `LeftoverCommitted` entry plus the `leftover_commit` column), before changed files are computed against the run's own `base_commit`.
- MCP config files: created with `create_new` and mode 0600 in a 0700 directory, removed by a drop guard; `sweep_mcp_configs(run_dir)` for startup.
- Tests: 587 in the three crates (core unit 447); the runner tests passed 8 runs in a row and 3 concurrent runs.

## Addendum 2026-11-08: implementation of step 8 (MCP server)

- Dependencies: `rmcp` 3.9.0 (`server`, `transport-streamable-http-server`, default features off), `axum` 0.8.9 (`http1`, `tokio`, default features off), `getrandom` 0.4.3; the workspace `tokio` gained `net`.
- `src/mcp/`: `McpServer` (start on `127.0.0.1:0`, `url`, `issue`, `attachment`, `shutdown`, stop on drop), `TokenRegistry` and `RunToken` (revoked on drop), the auth layer (401 missing or unknown token, 403 any `Origin`, with `rmcp`'s own Origin enforcement also on), per-role catalogs with `schemars` input schemas, `parse_call` with size limits, and the progress wait loop. Tests use the fake agent over real HTTP plus raw HTTP; 45 tests, stable over 6 runs.
- `ToolCall` is `{ caller, request: ToolRequest, tool_use_id, reply, cancel }`, with `request` a typed enum instead of `{ tool, args }`; `cancel` fires on client cancellation, run end or shutdown so the conductor can close a question. Step 9 wraps it in `ConductorCommand::Tool` through the `ToolSink::deliver` boxed future.
- `rmcp`'s default Host allowlist has portless entries and already accepts `127.0.0.1:<port>`; it is set explicitly and tested with localhost, `[::1]` and foreign hosts. `rmcp` answers `server/discover` itself. `tools/call` returns `CallToolResponse`; the initialize SSE stream starts with an empty priming `data:` event; `notifications/cancelled` cancels `RequestContext.ct` (tested).
- Size limits: section 4 refers to a "5.9" that does not exist. The server uses `Limits` (tasks, title, brief, commands), 20 000 characters for free text, 10 000 for the rationale, 40 for refs, and a 6 MiB body limit. `submit_summary.known_issues` is a string.
- `tool_refused` entries are written by the conductor for the refusals it makes; refusals at this layer (role, invalid arguments) return `isError` and log at `info`, since the MCP layer has no store. The periodic debug counters of section 12 are not built.
- The module carries `#![cfg_attr(not(test), expect(dead_code))]` until step 9 uses it. Tests: 632 in the three crates (core unit 492).

## Addendum 2026-11-08: implementation of step 9 (conductor: creation, session, inbox, plans, questions, messages, stops)

- Files: `orchestrator/leader/{mod,create,session,inbox,plans,questions,tools,control,dispatch,tests}.rs` (`plans.rs` and `control.rs` added for proposal/approval and messages/cancel; `dispatch.rs` is the seam for step 10). The orchestrator starts the MCP server on demand, sweeps MCP config files at startup and stops the server after the agents; `registry.rs` holds conductor handles and the repository lock.
- The conductor re-reads its model from the database after every acknowledged write. Delivery order: reserve channel room, write the delivery row, then send the text. Lazy resume of a `dormant` leader uses the oldest pending notice as its first message. The conductor drops a session as soon as the leader row shows it stopped (the runner writes the final state before its task reports the end; waiting for the task caused a race in the first runs).
- New `OrchestratorRecord::InboxSettled`: settling a notice changes its row, and every row change needs an entry.
- `reject_plan` requires non-empty feedback. A leader whose process is gone (`failed`, `interrupted`, `dormant`) has no transition to `cancelled`, so cancelling its orchestration sets the phase to `cancelled` and leaves the leader row as it was; views derive the stage from the phase first. `WorkerPatch` cannot clear `ended_at` or `failure`, so a restarted leader row keeps its previous values: views read them only while the state is final.
- Seams: `Conductor::dispatch()` is empty (approval already writes task rows, dependencies, slugs, versions, `current_plan_version` and the phase); replan side effects on active workers, worker `ask_leader` and the tools `answer_worker`, `read_result`, `accept_result`, `cancel_worker`, `run_checks`, `submit_summary` answer "not available yet" until steps 10 and 11. Orchestrator methods for step 12: `create_leader_orchestration`, `approve_plan`, `reject_plan`, `answer_question`, `send_leader_message`, `cancel_orchestration`, `restart_leader`.
- Tests: the conductor tests use a wrapper script that sets `FAKE_AGENT_STATE_DIR` for resumed fake agents (edition 2024 forbids `set_var`); the module is `cfg(unix)`. 656 tests in the three crates; the 24 conductor tests passed 14 consecutive runs after the race fix.

## Addendum 2026-11-08: implementation of step 10 (conductor: dispatch, worker questions, accept, failures, replans)

- `leader/dispatch.rs` (ready set, starts, run-task tracking, worker endings and their notices, `cancel_worker` for the leader and the user, replan stops), new `leader/accept.rs` (`accept_result`, `read_result`), `ask_leader` / `answer_worker` in `leader/questions.rs`. The conductor owns the worker run tasks in a `JoinSet` and stays alive until they have all ended; `Orchestrator::cancel` for a worker of a leader orchestration goes through the conductor. `ask_leader` keeps its reply in `Conductor::asks`, and a watcher sends `AskCancelled` when the MCP call is cancelled.
- New orchestrator records `WorkerQueued`, `WorkerCancelRequested`, `LeaderNotified`, `DispatchHalted` (every change set needs an entry). A question closed because its `ask_leader` call was cancelled gets `close_reason = "call_cancelled"` (not one of section 3's three reasons). No notice is sent for workers cancelled by `replan` or `orchestration`.
- Accepting the last subtask of the current plan sets the phase to `reviewing` and queues `all_accepted` here (6.3 and rule 30), not in step 11; approving a replan sets it back to `running`.
- `waiting -> succeeded` is refused by the state table: if the agent ends while its `ask_leader` call is still open, the conductor moves the worker back to `running` and writes `succeeded` itself.
- A rerun is pending when the current plan marks it and the latest attempt was created before that plan's `decided_at`; an attempt cancelled by a replan runs again automatically. A pending replan holds a subtask only if it changes more than its position.
- Seams for step 11: `run_checks` and `submit_summary` answer "not available yet"; a running check already blocks `accept_result`; cleanup and the merge into the base branch are not started.
- Tests: 669 in the three crates (core unit 529); the 85 conductor tests (13 new) passed 9 consecutive runs.

## Addendum 2026-11-08: design review decisions (mockups)

The phase 2a screens were mocked up with the app's tokens (eight screens: new orchestration with a leader, plan review, running graph with a question and the message box, board with a waiting worker, replan review, final summary, completed with merge, other Needs-you states) and reviewed with the user. Decisions for the remaining steps:

- **Suggested answers (plan addendum):** `ask_user` gains an optional `suggestion` (free text, `answer_max`). It is stored with the question (a new migration `0003`, since `0002` may already be applied to a development data directory), shown in `QuestionView.suggestion`, and the question card offers "Use the leader's suggestion", which fills the answer box. The leader brief tells the leader to suggest an answer when it has a reasonable default. Core part: step 11; UI: step 20.
- **Notifications (plan addendum):** the frontend watches `needs_user` per orchestration; when a new item appears (plan or replan version, question, summary, `leader_action`) and the window is not focused, it asks the shell to notify. The shell shows a system notification through `tauri-plugin-notification` (a new dependency and capability) and calls `request_user_attention(Informational)` on the main window (an X11 urgency hint, which also reaches a user on SSH with X11 forwarding, where system notifications do not). Clicking the notification focuses the window and opens the orchestration. Never steals focus. Shell part: step 15; frontend part: step 18.
- **Needs you layout:** the area sits between the orchestration header and the graph or board. A plan, replan or final summary takes the whole area; a question is a compact card with the answer beside it; when a worker panel is open the area collapses to one line with the first item and its action. Items are ordered: leader stopped or interrupted, plans and replans, questions oldest first, the final summary.
- **New state visuals (proposed tokens for step 18):** `waiting` uses the info pair with a question-mark glyph; leader `idle` the queued pair with a ring-and-dot glyph; `dormant` is shown as "Paused" with a dashed ring in the cancelled pair; blocked subtasks a lock in the queued pair, dimmed on the graph; accepted a merge glyph in the success pair; stages that need the user use the accent badge.
- **Graph:** leader on the left, solid edges for dependencies, dashed edges from the leader to subtasks without dependencies, skip edges arched above the row, a legend at the bottom left.
- **Keyboard:** Ctrl+Enter sends answers and messages; no approval is bound to Enter.

## Addendum 2026-11-08: implementation of step 11 (checks, review, cleanup, merge) and suggested answers

- New `leader/checks.rs`, `leader/review.rs`, `leader/tests/review.rs`; `shlex` 2.0.1 added (already in the lock file as a transitive dependency); `Timing.check_timeout` (30 minutes).
- Checks refuse shell syntax also in glued forms (`>out`, `2>&1`, a trailing `foo;`). A new record `CheckCancelled` is written when cancelling the orchestration or approving the result stops a running check. `submit_summary` is refused while any check runs and when it names a check that has not finished, so a summary never describes unfinished work.
- `merge_status` and `merge_into_base` are `Orchestrator` methods working from the database and git: a completed orchestration has no conductor any more. Approving while the leader is `failed`, `interrupted` or `dormant` has no stdin to close, so the leader row stays as it is.
- After `request_changes`, a replan that leaves nothing to run goes straight back to `reviewing` (`start_review_if_done` in `after_change`).
- Cleanup starts after the leader process has ended; the conductor stays alive until cleanup is done. Known gaps handed to step 12: a leader that ignores the closed stdin would block cleanup, and a crash during cleanup leaves `cleanup` NULL with nothing resuming it.
- Suggested answers (design review addendum): `ask_user` takes an optional `suggestion`, stored by migration `0003_question_suggestion.sql`, included in `get_status`, and the leader brief asks for one when there is a reasonable default (only the two brief snapshots changed).
- Tests: 688 in the three crates (core unit 548); 103 conductor tests stable over 8 runs.

## Addendum 2026-11-08: visual direction 2 adopted

After the first mockups, the user asked for a cleaner, lighter interface (Alethe was named as inspiration for its principles; no code or look is copied, `CONSTRAINTS.md`). A second direction was mocked up for all eight phase 2a screens and adopted on 2026-11-08:

- **Principles:** no app header strip (the brand sits at the top of the sidebar); surfaces separated by tone, not borders; state shown as a dot plus words, no filled badges; metadata in one quiet monospace line (base, orchestration branch, plan version); totals as small text; almost no helper sentences; thin line icons for secondary actions; one accent for the primary action, selection and things that need the user.
- **Theme:** both themes, following the system setting (no manual toggle); dark is the reference when designing.
- **Layout:** Needs you as an inbox under the title (expanded for the first item, one line per item when several or when the inspector is open); views Graph, Board and Activity (Activity holds the leader's events and the orchestration's decisions); the board shows only non-empty lanes (Queued, Running, Done, plus Problems for failed and stopped); the worker panel becomes an inspector on the right; plan, replan and summary are focused views in the main area with a sticky action footer; a message composer at the bottom of the running view.
- **New step 15b (before step 16): visual refresh.** Rewrite `DESIGN_SYSTEM.md` and `src/styles/tokens.css` for direction 2 (keeping `npm run check:tokens` and WCAG AA in both themes) and restyle the phase 1 screens (shell, sidebar, new orchestration form, board, worker panel) to it, checked in the real WebView in both themes. Steps 16 to 21 then build the leader screens in direction 2.
- The mockups are the visual reference for steps 15b to 21: `docs/concepts/ui-mockups/` (a navigable static prototype with 18 screens: the leader flow, the manual flow, home, usage, settings, states and dialogs; usage and most settings are proposals beyond phase 2a). See its README for how to view it.

## Addendum 2026-11-08: implementation of step 12 (core API, views, subscription, bindings)

- The 12 methods, views, subscription changes and error mapping in `api/`; new `tests/api_leader_{flow,wire,subscription}.rs`. Bindings regenerated; the CLI and the frontend got only the changes needed to compile (optional `task_id`, new error codes, `waiting` counted, fixtures).
- Deviations: `MergeOutcome` gains `conflicts`, and `MergeStatus` carries `orchestration_branch`, `merged_at` and `merge_commit`; a blocker is a normal result, not an error. `LeaderError::CannotRestart` is split into `RepoMissing`, `OrchestrationBranchMissing` and `OrchestrationBranchChanged`. `NotLeaderOrchestration` maps to `conflict`. `NeedsUser.questions` lists the open question refs and `review` is the pending summary id, so any new item changes `needs_user` (the notification trigger). `OrchestrationSummary.last_event_id` also counts plans, questions and summaries. `OrchestrationDetail.tasks` is filled in manual mode only and `subtasks` in leader mode only. Plan input is validated in the conductor (it needs the current plan). A leader view shows `failure`, `ended_at` and `exit` only while the leader has no process.
- Detail views are rebuilt per touched orchestration and sent when their `last_event_id` is above the cursor; a check's `output_seq` is read with SQL `json_extract`; `StreamMessage` allows `clippy::large_enum_variant`.
- Fixes from step 11: a conductor timer stops a leader that ignores its closed stdin after `kill_grace` (it ends `cancelled`); at open, `Start::Cleanup` resumes cleanup for completed orchestrations whose `cleanup` is NULL. Also fixed: `user_command` retried a command left in the mailbox of a conductor that had ended, which made a `cancel_orchestration` test flaky.
- `eslint.config.js` lints `docs/**/*.js` (the UI prototype) with browser globals.
- Tests: 755 in the three crates (core unit 600), desktop 18, frontend 272; api and conductor tests stable over repeated runs.

## Addendum 2026-11-08: implementation of step 13 (headless CLI)

- `crates/briareu-cli/src/leader/{mod,model,render,input}.rs` (the loop shared by `lead` and `resume`, the subscription folded into one-line events with Needs-you items printed in full, the texts for plans, questions, summaries and checks, command parsing), `commands/{lead,resume}.rs`, leader sections in `show`, orchestrator entries rendered in words in `log`, `CliError::Cancelled` (exit 1). Seven end-to-end tests in `tests/lead.rs` with the real binary and scripted fake agents, stable over 13 full runs and 3 concurrent runs.
- Deviations: no literal prompt string (it would interleave with live lines), only a hint line at start; extra commands `help`, `status` and `resume` (an alias of `restart`). In `--json` mode the first stdout line is `{"response": ...}` with the created or opened `OrchestrationDetail` (the client needs the id and cannot call `list` while the data directory is locked); an `ApiError` is printed as `{"response": <ApiError>}` and recognized by its `code`. The loop ends with exit 1 when cancelled; after completion once merged or when stdin closes (`merge` stays available until then); with exit 0 and a `briareu resume` hint on stderr when stdin closes or `quit` is typed while something waits for the user.
- Example of the human output:

```
Orchestration 641f2a3d: Build the thing...
stage: planning
plan v1 proposed by the leader (1 subtasks)
stage: awaiting approval

Needs you: plan v1 by the leader (pending) waits for your decision
  Subtasks:
    s1  Add model [claude_code]
  Commands: approve, reject <feedback>.
```

## Addendum 2026-11-08: implementation of step 14 (real-run check)

- The headless scenario of Verification passed with real Claude Code 2.1.319 (`claude-haiku-5-5` as leader and workers), driven by a script over `briareu lead --json`, for about $0.31 in total; orchestration totals matched the sum of the worker rows (nothing counted twice). Highlights: the leader read the repository, proposed a plan, took the rejection feedback and proposed again; a dependent subtask started only after its dependencies were accepted, with at most two workers at once (the model once forgot a dependency and fixed it itself in a replan); `npm test` ran as a check on the orchestration branch and a `ls -la` check was refused (`check_refused`, `tool_refused`) and reported in the summary; two workers asked the leader at the same time and the leader forwarded one combined question to the user, whose answer reached both; request changes, a second summary, approval and cleanup (worker worktrees and branches removed, orchestration branch kept); the merge into `main` was refused with a dirty tree (paths listed, nothing changed) and then created a merge commit with the project's tests passing; Ctrl-C gave exit 130 and `briareu resume` brought the leader back, which proposed a replan with `rerun` for the interrupted subtask. The human mode was also checked by hand.
- **Fixed, each with a test that fails without the fix:** workers launched without `--model` used the CLI default (opus; one worker cost $0.17): dispatch now passes the subtask's model, else the orchestration's; the `lead`/`resume` loop printed no install hint when the leader's CLI could not start; the worker footer told workers to commit, which they cannot (no git), so it now says no git add or commit is needed; after a failed restart the `restarted` notice told the leader it "stopped because the agent CLI was not found" although it never ran, so start failures now say an earlier attempt to start failed and interrupted no subtask.
- **Verification item 10, actual behavior:** with `--claude-program /nonexistent`, `briareu lead` refuses to create the orchestration (`leader_unavailable`, exit 2) instead of creating it and stopping the leader; `leader_stopped` with `cli_not_found` appears when a restart runs with a missing program. Failing at creation is the better behavior; this addendum replaces the item's wording.
- **Flaky test fixed:** `show_and_log_render_leader_data_with_control_characters_escaped` (step 13) raced the delivery of a `tell` against the end of the scripted leader's turn (a leader that ended idle became `dormant`, the test expected `interrupted`); the scripted leader now never ends its turn. It passed 12 isolated runs and 3 full-suite runs afterwards.
- No new stream shapes appeared, so no fixture was added. Not verified here: the manual desktop scenario (step 22).

## Addendum 2026-11-08: implementation of step 15 (Tauri shell) and the shell part of notifications

- Quit confirmation: `Desktop::running()` returns `Running { leader, workers }`; a leader counts while `queued`, `starting`, `running`, `waiting` or `idle` (a `dormant` one does not). `messages::quit_prompt(leader, workers)` writes whole sentences ("The leader and 2 workers are running. Quit and stop them?", "The leader is running. Quit and stop it?").
- Notifications: `tauri-plugin-notification` `=2.7.0` (2.8.0 was only 11 days old), registered in Rust; a `notify_user { title, body }` command (`allow-notify-user` is the frontend's only new permission, no plugin permission and no npm package) shows the system notification and then calls `request_user_attention(Informational)` on the main window, never focusing it. Without a notification service (the normal case over SSH) it logs a line and still requests attention; it always returns normally. An empty title is ignored; title and body are trimmed and cut to 120 and 400 characters. `Transport.notifyUser(title, body)` is implemented in `bridge.ts`; the fake transport records calls. Wiring it to `needs_user` is step 18.
- Tests: desktop 22, frontend 274.

## Addendum 2026-11-08: implementation of step 15b (visual refresh to direction 2)

- The code of this step landed in commit `029e85c` ("update docs", made by the user while the step was running, together with the user's context-providers plan); the visual-check note in `src/CLAUDE.md` followed separately.
- `DESIGN_SYSTEM.md` and `src/styles/tokens.css` rewritten for direction 2 (dark is the reference, both themes follow the system): role-based `--color-*` names kept where they fit; added `--color-sidebar`, `--color-surface-strong`, `--color-surface-overlay`, `--color-running`, `--color-idle`, tints for the running halo and for added and changed lines, `--text-2xs`, half-step spacing, `--radius-xl`/`--radius-2xl` and inspector, lane, row, switch, icon-button and empty-state sizes; removed the `--state-*` tokens, the `-subtle` status tints, `--color-surface-sunken`/`-hover`, `--shadow-sm` and the phase 1 layout sizes. `scripts/check-tokens.js` measures every pair on all six surfaces in both themes (119 tokens, 148 pairs, WCAG AA).
- Restyled: the shell (no header strip; brand, New, Home and the connection banner in the sidebar), home and first-run empty state, the orchestrations list (dot, goal and cost; state words and worker counts), the manual new-orchestration form (bypass as a switch), the orchestration view (title, state, a "manual" chip, a monospace metadata line, small totals), the board and cards, the worker inspector (Events, Raw, Files tabs), dialogs, toasts and notices.
- **Board lanes:** Queued, Running (starting, running, waiting), Done (succeeded) and Problems (failed, cancelled, interrupted), shown only when non-empty; this replaces phase 1's five fixed columns.
- Differences from the prototype, kept on purpose: field borders use `--color-border-strong` (3:1 for controls); sidebar rows carry a second line with state words and counts; cards keep provider, tokens and last step (rule 12); the inspector docks from 1200 px and overlays below; lanes are 220 px and scroll sideways; queued cards are not dimmed (contrast).
- Checked in the real WebKitGTK app under Xvfb in both themes at 1440x900 and 960x600, with orchestrations seeded through the CLI and the fake agent. Tests: frontend 284.

## Addendum 2026-11-08: the prototype is binding

After opening the app, the user decided that the screens follow the approved prototype (`docs/concepts/ui-mockups/`) exactly, and that any deviation needs the user's approval before it is committed. Consequences:

- Steps 16 to 21 build the leader screens as the prototype draws them, pixel for pixel, in both themes; real-app screenshots are compared with the prototype's before each commit.
- The deviations of step 15b go back to the prototype in the steps that touch those screens: one-line sidebar rows (dot, goal, count), cards with only what the prototype shows (title, ref, model, elapsed time, cost, state words or last step; provider, tokens and the rest move to the inspector), fields drawn as in the prototype (filled surface; their labels identify them), lanes and the inspector sized as in the prototype, a dimmed blocked card as in the prototype, and the home view as drawn. This relaxes rule 12 of the phase 1 plan (card fields) in favor of the prototype; the phase 1 plan records it.

## Addendum 2026-11-08: implementation of step 16 (frontend store and libs)

- `appState.ts` (`DetailEntry` gains the six leader row kinds, merged by "newer `last_event_id` wins"; `AppState.mergeStatus`), `appStore.ts` (the twelve actions with typed errors, merge status fetched after each change of the orchestration and after review, merge, restart and cancel actions, cleared when focus changes), new `graphLayout.ts` and `needsYou.ts`, leader-mode cards in `board.ts`, plan rules in `validation.ts`, leader fixtures. Frontend tests: 342.
- APIs: `selectNeedsYou(state, id)` (items in the design-review order, each with a `key`); `selectSubtaskCards(state, id)` (one card per non-removed subtask in plan order, with its lane); `selectGraph(state, id)` (`source: plan | pending | empty`, layout, leader and nodes); `selectPendingPlan(state, id)`; `layoutGraph(inputs, metrics?)` (pure, memoized on structure); `newNeedsItems(prev, next)` and `needsKeys(needs)` for notifications; `validatePlan(...)`, `planApprovalErrors`, `currentPlanOf`, `wouldCreateCycle`.
- Leader-mode cards use the prototype's four lanes (Queued, Running, Done, Problems; failed, conflict, cancelled and interrupted go to Problems). Subtask rows carry no orchestration id, so they are routed to the focused orchestration; rows of an orchestration whose snapshot is not loaded are dropped. The leader node sits on the first column at the subtask node height, a few pixels off the prototype's hand placement. User plan edits skip the rationale rule; provider availability is checked when the provider list is known. `getPlanVersion` stores the whole plan, replacing a cut copy at the same event id.

## Addendum 2026-11-08: implementation of step 17 (new orchestration with a leader)

- `NewOrchestrationPage` rewritten to `new.html` and `new-manual.html` of the prototype: "Who splits the work" (a leader agent, default; me), the leader form (goal, repository with Browse and its check line, leader CLI from `app_info.leaders` with a missing CLI disabled, model prefilled from `last_leader`, parallel limit, commands as chips with "+ Add", the permissions switch, the Start footer) calling `create_leader_orchestration`, and the manual form as drawn (filled fields, the subtasks grid with the prototype's icons). New `ui/` primitives `Select`, `Switch`, `LinkButton`; `Field` gains `FieldGroup` and a note slot; fields are the prototype's filled surface (the 3:1 border of step 15b is gone). Tokens added: `--space-5h`, `--measure-form-compact`, six `--size-col-*`.
- States the prototype does not draw, built in its vocabulary: "+ Add" opens a small mono input in the chip row (Enter adds, Escape closes); a chip shows its remove control on hover or focus; field errors as text with a danger border; a "Checking the repository..." line; a disabled Start carries its reason for assistive technology. The form's bypass notice and the Alt+Arrow tip are not drawn in the prototype and were removed (Alt+Arrow still works and is announced). The bypass warnings on the orchestration and its cards (plan rule 9) remain the job of step 18.
- Compared side by side with the prototype captures in the real WebKitGTK window, both themes, 1440x900 (and 960x600 for scrolling and clipping). Frontend tests: 362.
- Decided by the user after step 17: keep the undrawn interaction states as built; when no leader CLI is installed, show a visible line under Leader in the style of the repository check ("Claude Code not found. Install it, then check again.", later linking to the integrations screen) instead of a silently disabled Start (to do right after step 18).

## Addendum 2026-11-09: implementation of step 18 (orchestration view)

- Interrupted on 2026-11-08 and kept in a stash, finished on 2026-11-09 after an independent code review and a side-by-side check against the prototype rendered in the same engine as the app (WebKitGTK).
- Built: the header (title, stage, metadata line with base, branch and plan version, totals, the Activity shortcut and a **More** menu with **Cancel orchestration** and the confirmation of `dialogs.html`, leader mode only because the core refuses it for manual orchestrations); **Needs you** as one line per item in the design-review order (several items show the wait as "6 min"; collapsed to the first item while the inspector is open); the Graph, Board and Activity tabs (Graph comes in step 21); board cards per subtask in the four lanes; the inspector as in `board.html`; the Activity view; the message box; one-line sidebar rows; Home; the notifications hook (`useNeedsNotifications`), with the shell part from step 15. New `ui/Menu`. Tokens added: row, tab, time-column, rail and key-value label sizes, a small icon button, `--measure-home`, four column widths, `--opacity-dimmed` and `--opacity-disabled`.
- **Activity folds a leader turn into the decision it made** (`readLeaderLog` in `activityModel.ts`): the turn's own tools (not Briareu's MCP tools) are listed under the decision ("accepted s1 Export endpoint", "forwarded the question from s3", "proposed plan v1") and its cost on the right. Records in the leader's log (`plan_proposed`, `question_asked`, `summary_submitted`) attach to the turn that wrote them; `accept_result` and `answer_worker` leave no leader-log record, so they are matched by the call's input and the row's time inside the turn. A turn with no decision keeps a row only for its text or its own tools. Workers started together (first attempts, same base commit, none depending on another, within 3 s) are one row ("started s1 Export endpoint and s2 CSV formatter", "Both from main@4f2a91c, at once."). The worker Events tab leaves out usage reports and three orchestrator records that repeat a neighbour or are bookkeeping (`worker_queued`, `question_asked`, `leader_notified`).
- **Forwarded questions:** when the leader forwards a worker's question (`forwards_question_id`), Needs you names the worker's subtask, the card says "waiting for your answer" and the inspector adds "Answer above", which moves focus to the item in Needs you.
- **User decisions (2026-11-09):** estimated costs show as the prototype draws them, with a tooltip, and "(est.)" stays in the inspector (rule 13 relaxed, recorded in the phase 1 plan). Each orchestration has its own message box bound to its own leader, with a draft per orchestration that survives switching (kept in the store; a send belongs to the orchestration that made it). The More menu with Cancel orchestration is built now. Home's full Needs-you card comes with step 20; Usage, Settings, the profile switcher and Home's right column come with their phases.
- **Approved deviations:** the worker Events tab keeps phase 1's lifecycle rows (state changes, process start with its arguments, session start, stderr); the header shows tokens, the plan version and More in every view (the prototype varies between screens; `activity.html` was followed); no More menu on manual orchestrations; the cancel dialog has no "Delete the branches too" (the core has no such option) and says that branches and worktrees stay, as the core does (rule 36); agent prose on a card's last line uses the regular font and the secondary color (only commands are mono); the bypass warning is a card under the header. Deferred: the expanded Needs-you bodies (the leader-stopped reason, "s2 and s3 were running", the answer box) and the question's Answer and Use suggestion links to steps 19 and 20, with Answer and Review disabled with their reason until then; the leader's inspector to step 21 (the leader node). The prototype's "Leader passed your message on to s1 and s2" has no counterpart: the leader has no tool that messages workers.
- Fixed from the review: the page is keyed by orchestration (no state leaks between orchestrations); a replan is told by `based_on` everywhere; an interrupted card shows "-" as its elapsed time; `formatTokensShort` rounds before choosing the unit; log pages that arrive after a focus change are dropped; an orchestration that appears after start-up notifies; the new-orchestration form follows the view's mode; plurals, lists ("s1, s2 and s3") and numbers through `format.ts`; copy moved into `messages.ts` files; dead code removed.
- Known gap logged: at 960x600 the board's sideways overlay scrollbar is drawn over the overlaying inspector, a WebKitGTK compositing issue that predates this step (`docs/backlog/bugs/2026-11-09-board-scrollbar-over-inspector.md`).
- Checked in the real WebKitGTK app under Xvfb with the fake agent: both themes at 1440x900 and 960x600 (home, board with the inspector, Activity, manual orchestration, leader stopped, interrupted, the More menu and its dialog, the message box across orchestrations). Frontend tests: 511.

## Addendum 2026-11-09: the leader's check line (decided after step 17)

- When the chosen leader CLI cannot lead, a line under the Leader, Model and Parallel row says why, in the look of the repository check: "Claude Code not found. Install it, then check again." with a **Check again** link, or "<CLI> cannot use Briareu's tools, so it cannot lead." Nothing is drawn when the leader can lead. Start stays disabled with its reason for assistive technology, as before.
- Check again calls the new store action `refreshAppInfo` (the core looks for the agent CLIs on every `app_info`), shows "Looking for Claude Code..." meanwhile and a toast if the call fails. The option of a CLI that is missing now reads "(not found)" instead of "(not installed)", the same words as the line and short enough for the 200 px column. A link to the integrations screen comes with phase 2b.
- Checked in the real WebKitGTK app with no `claude` on the PATH, both themes, 1440x900 and 960x600. Frontend tests: 514.

## Addendum 2026-11-09: MCP sessions live as long as their agent run

- Found while checking step 19: `rmcp`'s `LocalSessionManager::default()` closed a session after five minutes without a request, so a leader idle while the user read its plan got `404 Session not found` on its next `propose_plan` and the orchestration stayed in Planning (`docs/backlog/bugs/2026-11-09-mcp-session-idle-timeout.md`). Section 4 now holds: sessions have no idle timeout, and `bind_session_to_run` (an axum layer behind the auth layer) closes a session `McpConfig::session_close_grace` (5 s) after the run that opened it ends, once that run's last "run ended" answers are out. Rust tests: 769.

## Addendum 2026-11-09: implementation of step 19 (plan review and replan diff)

- New `components/plan/`: `PlanReview` (the focused view of `plan.html` and `replan.html`, with its sticky footer), `PlanTable` (one ARIA table for both, rows in read, edit and removed form), `FeedbackDialog`, the pure model in `draft.ts` (rows to `PlanInput`, edits counted, a local `PlanDiff` against the approved plan so the Change column follows the user's edits), `usePlanDraft` (the draft lives above the view, so stepping away keeps it), `planRows.ts` (Runs and Change words) and `briefDiff.ts` (a word-level highlight of a changed brief). `CancelOrchestrationDialog` was extracted from the header menu and reused by the plan footer. `ui/Menu` gained a link-styled trigger, a disabled item's reason and focus back to the trigger; `TextField`/`TextArea` a `tone="inset"` for fields on a raised surface; `format.ts` `shortModel` ("haiku-5-5", the plan chips), `modelFamily` ("haiku", the board cards as `board.html` writes them) and `formatCommaList`. Tokens: `--measure-plan`, `--measure-prose`, `--leading-reading`, the plan and replan column widths, `--offset-plan-index`, `--offset-plan-index-open`, `--space-px`.
- Where it shows: a pending first plan fills the main area (no tabs, no Needs-you row for it); a replan shows in Needs you as "Change to approve · s2 changed, 1 added" with Review, which opens the replan view. Review is enabled for plan items (Answer still waits for step 20). The header says "Replan to approve" while a replan waits.
- **The replan is editable** (the user's decision, against the prototype, which draws no edit controls there): the same Edit and More actions in a sixth column, with accepted subtasks read-only; an edited replan is approved with `edited`, and its footer says "1 edit, saved as version N when you approve".
- Choices for states the prototype does not draw, in its vocabulary: "Back to the board" at the right of the heading row (a first plan stays remembered as stepped away, per version); the More menu of a row (Move up, Move down, Remove); the dependency menu lists the other subtasks with a cycle disabled and "would create a cycle" beside it; a removed subtask in a replan is a struck-through row with "removed" in the danger color ("running now, approving stops it" when it runs); "rerun" in the warning color; the paused-leader line of `states.html` under the rationale; a subtask with no model shows "default"; the feedback dialog (required text, Ctrl+Enter sends); "Loading the whole briefs..." until a cut brief is fetched whole, so a cut brief is never sent back. The notice "Version N replaced version M" appears only when it dropped the user's edits: the core takes no new proposal while one waits, and a decision made in this view settles the draft first, so a fast leader answering a rejection does not show one.
- Fixed during the visual check: the heading on the page's 20 px line (it sat 1 to 2 px low), the "Back to the board" button kept from growing the title row, the dependency chip's remove control shown only on hover or focus as the command chips of step 17 (it cut the chip's words), the replan footer's line at the start as drawn, the open row's number at the title field's text, board cards naming the model family.
- Checked in the real WebKitGTK app with the fake agent, both themes, 1440x900 and 960x600: approving a plan with an added dependency (the core made version 2 and s3 waited for s1 and s2), sending feedback (Ctrl+Enter) and receiving version 2 after 370 idle seconds, the replan diff with the highlighted brief and the restart note, approving the replan (s2 restarted, the new subtask blocked by s2). Frontend tests: 599.


## Addendum 2026-11-10: implementation of step 20 (questions, final summary, merge, restart and resume, sidebar marker)

- **Core, decided by the user (plan addendum of the same day):** `submit_summary` takes a required `verdict` (`ready`, `ready_with_issues`, `not_ready`; `VerdictArg` in `mcp/tools.rs`), stored in `SummaryBody.verdict` (`SummaryVerdict`, `None` in a summary stored before it); the leader brief names it (two prompt snapshots changed). The summary's changed files are now `BranchFile` (path, status, `added`, `removed` from `git diff --numstat` between the base and the branch, `None` for a binary file and in a summary stored before), in `review_summaries.changed_files` and `ReviewSummaryView.changed_files`; no migration, the JSON reads old rows. `briareu lead` prints the verdict and the counts. Bindings regenerated (`BranchFile`, `SummaryVerdict`).
- **Needs you** (`components/leader/NeedsYou.tsx`, `QuestionCard.tsx`, `needsRow.ts`): a single question or a stopped leader opens in place, as `running.html` and `states.html` draw them; several items stay one line each, and Answer opens that question where its row was (beside the inspector, Answer closes the inspector first). The question card: who asks ("asks", or "asks, through the leader" for a forwarded one), the wait, the question, its context, the worker's own words when the leader put it differently, "Suggests:" or "Leader suggests:" with Use suggestion, and the answer box (Enter or Ctrl+Enter sends; empty, too long and refused answers say why; the text is kept per question while the inbox collapses). The leader stopped: the reason from the leader's hints ("Claude Code is probably not signed in...") or its failure, then Restart leader and Leader activity. Interrupted: "s2 and s3 were running" from the subtasks whose latest worker is interrupted, then Resume and Cancel orchestration. "Answer above" now focuses the answer box of an open question, else the row's action.
- **Final summary** (`SummaryReview.tsx`, `CheckOutputDialog.tsx`): a focused view like the plan's, opened by itself when a summary waits and again from Review after Back to the board. The verdict titles the recommendation's callout (success, warning or danger dot); what each subtask did; known issues (hidden when empty); every command of the checks the summary names, with its duration ("18.2 s", new `formatCheckDuration`), "exit N" or "timed out" in the danger color when it failed, and "output", which opens the command's output (the summary's last 4 KiB, or the leader's log entry fetched whole when that was cut); the changed files with their letter, path and "+31 -4". Footer: Request changes (the plan's feedback dialog, now with its words as a prop) and Approve result.
- **Completed** (`CompletedView.tsx`, `CleanupResult.tsx`, `MergeAction.tsx`, `mergeBlocker.ts`, `resultTimeline.ts`): a completed leader orchestration opens on its result as `completed.html` draws it, decided by the user: "Open the graph and every event" opens Activity in the normal views, whose tab row then ends with "Back to the result". The clean-up sentence counts the deleted worker branches (a spinner while it runs; errors listed with how to remove them by hand); Merge into `<branch>` with every blocker in words (dirty tree with its paths, branch not checked out, repository or branch missing, branch changed), Check again, conflicts found while merging, "Merged into main as e71b5f0." once merged, and only a sentence after a detached start; "Or do it yourself" with `git merge <branch>` and Copy (a new `text` variant of `CopyButton`); "What happened" from the detail's rows: plans proposed, approved (with what changed), edited or sent back, answers, messages, checks passed or failed, summaries and their decisions, the merge.
- **Sidebar and Home:** a completed leader orchestration whose branch is not merged says "not merged" after its goal (`completed.html`'s sidebar); none after a detached start. Home's card is `home.html`'s: the first item's who and what, the goal, the wait, the question, then its action and Open the orchestration; Home fetches the rows of such an orchestration once (`peekOrchestration`, no subscription). Answer and Review open the orchestration; Restart leader and Resume act from Home.
- Choices for what the prototype does not draw: below `bp.docked` (1200 px) the summary's and the result's side column follows the main one (at 960 px the two columns crushed the rows); the failed check's exit code; the header stays the same in every view (the approved deviation of step 18), so summary.html's "at e71b5f0" and minutes are not drawn; `Notice` gained a success tone. The header's stage words for `awaiting_review` follow the prototype, "Result to review"; the inbox row and the notification keep "Result to approve". Tokens: `--measure-result`, `--size-col-result-side`, `--size-col-did-ref`, `--size-col-did-title`, `--size-col-timeline-time`.
- Checked in the real WebKitGTK app under Xvfb with orchestrations seeded by `briareu lead --json` and the fake agent (a question, a summary with a failing check, a completed one on a dirty `main`): Home, the inbox rows and the open question, answering with the suggestion (the question left the inbox), the summary, the completed result with the dirty-tree blocker, Activity and Back to the result, in Quiet dark and Briareu light at 1440x900 and 960x600. Tests: Rust 3 new (verdict schema, line counts, old rows), frontend 688 (from 599).

## Addendum 2026-11-10: implementation of step 21 (graph)

- New `components/graph/`: `GraphView` (the dotted field of `running.html`, scrolling when the plan is larger than the view; one SVG for the edges, then the leader node and one node per subtask placed by `layoutGraph`), `counts.ts` (the views row's "1 accepted · 1 running · 1 waiting · 1 blocked") and its copy. The layout and `selectGraph` are step 16's, unchanged: positions depend only on the plan's structure, so state changes never move a node.
- Subtask nodes are the board's cards (`BoardCard` gained a `node` variant placed by the layout, with the prototype's tighter gap and its stronger dimming of a blocked node), so a node and its card always say the same thing and open the same inspector. The one difference the prototype draws: an accepted node adds its merge commit in monospace ("accepted 4c1e0b2"); the board card does not.
- The leader node: its dot, "claude code · opus-5-5", its state and cost ("paused" for a dormant leader, as the design review named it). It opens the leader's inspector, now its own variant of the worker panel (spec 10, "Leader panel"): Events and Raw, no Files tab, no Cancel, no branch or worktree, and "Runs" in place of "Attempt" (the leader row's attempt is its launch number).
- Graph is the first view of a leader orchestration (spec 10); the Graph tab is enabled. Before the first approval the pending plan's structure is drawn greyed with nothing to open; before any plan, "No subtasks yet." as on the board.
- Edges as `running.html` draws them: dashed and light from the leader to the subtasks without dependencies, solid with an arrow for a dependency, arches over skipped columns (from the layout). Tokens: `--size-graph-grid`, `--stroke-graph-edge`, `--dash-graph-leader-edge`, `--opacity-graph-edge`, `--opacity-graph-leader-edge`, `--opacity-graph-dimmed`; node width and row height stay the layout's numbers in `lib/graphLayout.ts`, documented in `DESIGN_SYSTEM.md`.
- Not drawn, because the binding prototype (direction 2) has none: the legend the first mockups had at the bottom left.
- Checked in the real WebKitGTK app under Xvfb with the fake agent as `claude` on the PATH, creating the orchestration from the form: the pending plan greyed, then the live graph with an accepted, a failed, a waiting and a blocked subtask, the counts, a node's inspector and the leader's, in Briareu light and Quiet dark at 1440x900, and the graph scrolling beside the inspector. Frontend tests: 696.

## Addendum 2026-11-10: implementation of step 22 (example, docs and end-to-end check)

- **Example:** `examples/leader-feature/` with a README, `seed.sh` (a throwaway Node project with one module and one test, committed on `main`; it refuses a directory that exists) and `lead.json` (the Verification goal, haiku for the leader and the workers, concurrency 2, `npm test` and `node`).
- **Commands:** every command of Verification passed (774 Rust tests in the core, CLI and fake agent; bindings regenerated from nothing and identical; 696 frontend tests, lint, typecheck and build; desktop clippy; no agent process left). Quality snapshot: `docs/quality/2026-11-10-phase-2a-leader.md`.
- **Headless scenario, real Claude Code with haiku (about $0.05 over four orchestrations):** 3 to 8 passed. The rejected plan came back with a README subtask; two workers ran at once; `tell` reached the leader (`message_received` and a `user_message` notice in its log); `npm test` ran as a check; the summary carried the verdict and line counts; `changes` led to a replan and a round 2 summary; `approve-result` removed every worker worktree and branch and kept the orchestration branch; `merge` was refused on a dirty tree with nothing changed, then merged into `main`. The leader chose no dependency in this repository (its reason: the parts touch different files), which the rules allow. 9 passed: Ctrl-C exited 130, `resume` listed the interrupted subtask, and `restart` brought the leader back with a replan that runs it again (attempt 2). 11 passed: the worker asked the leader, the leader forwarded the question to the user (q2), the answer reached the worker and it finished. 10 differs from the text, by an earlier decision: since step 17 a missing leader CLI is refused before the orchestration is created (exit 2, nothing created); when the CLI disappears afterwards, `restart` leaves the stage at leader stopped with the install hint, as the step expected.
- **Desktop scenario, real Claude Code with haiku (about $0.03):** the form with the leader, the model and two commands; the first plan edited (the subtask's model) and approved as version 2; the summary with its verdict, checks and files; Request changes; a question from the leader answered in place; the replan reviewed, edited (model and an added dependency) and approved as version 4; the graph with the dependency; the round 2 summary approved; the clean-up sentence and "What happened"; **Merge into main** disabled on a dirty tree with the path, enabled after Check again on a clean one, and merged. Restarting the app after it was stopped showed the leader stopped (below). Leaving while a plan waits, with nothing running, kept the plan waiting with the leader dormant and no Resume; approving started the leader again by itself (checked with the fake agent). The screens were checked at 1440x900 and 960x600 in both themes during steps 19 to 21.
- **The account's usage limit, met for real:** during the desktop run Claude Code stopped on the account's five-hour limit. The leader stopped with the CLI's own words in Needs you ("You've hit your 5-hour limit · resets 1:50pm"), the worker that was starting failed, and once the limit reset **Restart leader** brought the leader back, which proposed running the failed subtask again; approving it finished the orchestration. No change needed.
- **Fixed, found in the desktop run:** after the user edited an accepted subtask's model, every replan the leader sent was refused ("s1 is accepted and cannot be changed"), because the leader could not see the stored model and a replan must repeat an accepted subtask unchanged; it ended by asking the user. `get_status` now lists each subtask's provider and model (the brief on request, as before); the refusal names the value to keep ("keep its model `haiku`"); the leader brief says to copy accepted subtasks from `get_status` with `include_briefs`, since the user may have edited them (two prompt snapshots changed). After the fix, the restarted leader repeated the edited subtask correctly.
- **Fixed:** a merge refused on a dirty tree now lists the uncommitted paths in `briareu lead` and `resume` and says nothing was changed, as Verification 8 asks.
- **Logged:** the remove control of a command chip covers the end of the command on hover (`docs/backlog/bugs/2026-11-10-command-chip-remove-covers-text.md`), older than this step.
- Phase 2a is complete: the plan and this spec are marked implemented.
