-- Phase 2a: leader orchestrations (spec 3.2). Applied before `foreign_keys` is switched on,
-- which the table rebuilds below need; `rusqlite_migration` runs `foreign_key_check` afterwards.
-- No down migration: restore `orquestra.sqlite3.bak-v1` and install the previous build.

-- orchestrations: new columns only. Existing rows become manual orchestrations.
ALTER TABLE orchestrations ADD COLUMN mode TEXT NOT NULL DEFAULT 'manual' CHECK (mode IN ('manual', 'leader'));
ALTER TABLE orchestrations ADD COLUMN phase TEXT CHECK (phase IN
  ('planning', 'running', 'reviewing', 'awaiting_review', 'completed', 'cancelled'));  -- NULL in manual mode
ALTER TABLE orchestrations ADD COLUMN leader_provider TEXT;
ALTER TABLE orchestrations ADD COLUMN leader_model TEXT;            -- NULL = CLI default
ALTER TABLE orchestrations ADD COLUMN orchestration_branch TEXT;
ALTER TABLE orchestrations ADD COLUMN orchestration_worktree TEXT;
ALTER TABLE orchestrations ADD COLUMN orchestration_tip TEXT;       -- last commit Orquestra put on the branch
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
INSERT INTO tasks_new (id, orchestration_id, position, title, slug, brief, provider, model)
  SELECT t.id, t.orchestration_id, t.position, t.title, t.slug, t.brief, o.provider, o.model
  FROM tasks t JOIN orchestrations o ON o.id = t.orchestration_id
  ORDER BY t.rowid;

-- workers: rebuilt. The leader is a row with role 'leader' and no task.
CREATE TABLE workers_new (
  id                  TEXT PRIMARY KEY,
  orchestration_id    TEXT NOT NULL REFERENCES orchestrations (id),
  task_id             TEXT REFERENCES tasks (id),
  provider            TEXT NOT NULL,
  model               TEXT,                    -- from session_started, else the requested one
  state               TEXT NOT NULL CHECK (state IN ('queued', 'starting', 'running', 'waiting', 'idle',
                        'dormant', 'succeeded', 'failed', 'cancelled', 'interrupted')),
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
  -- new in phase 2a:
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
INSERT INTO workers_new (
    id, orchestration_id, task_id, provider, model, state, failure_reason, failure_message, branch,
    worktree_path, pid, session_id, exit_code, exit_signal, started_at, ended_at, cancel_requested_at,
    usage_input, usage_output, usage_cache_read, usage_cache_write, usage_final, cost_usd, cost_final,
    last_step, denials, changed_files, hints, created_at, last_event_id, role, attempt, base_commit)
  SELECT
    w.id, w.orchestration_id, w.task_id, w.provider, w.model, w.state, w.failure_reason, w.failure_message,
    w.branch, w.worktree_path, w.pid, w.session_id, w.exit_code, w.exit_signal, w.started_at, w.ended_at,
    w.cancel_requested_at, w.usage_input, w.usage_output, w.usage_cache_read, w.usage_cache_write,
    w.usage_final, w.cost_usd, w.cost_final, w.last_step, w.denials, w.changed_files, w.hints,
    w.created_at, w.last_event_id, 'worker', 1, o.base_commit
  FROM workers w JOIN orchestrations o ON o.id = w.orchestration_id
  ORDER BY w.rowid;

-- events: rebuilt only to allow source 'orchestrator' (a CHECK cannot be altered). Ids are kept.
CREATE TABLE events_new (
  id               INTEGER PRIMARY KEY AUTOINCREMENT,  -- global cursor, commit order, never reused
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),
  seq              INTEGER NOT NULL,                   -- 1-based, per worker
  ts               INTEGER NOT NULL,
  raw_line_seq     INTEGER,                            -- the raw line it came from, if any
  source           TEXT NOT NULL CHECK (source IN ('agent', 'runner', 'orchestrator')),
  kind             TEXT NOT NULL,                      -- AgentEvent, RunnerRecord or OrchestratorRecord kind
  payload          TEXT NOT NULL,                      -- JSON
  UNIQUE (worker_id, seq),
  FOREIGN KEY (worker_id, raw_line_seq) REFERENCES raw_lines (worker_id, line_seq)
);
INSERT INTO events_new (id, orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, payload)
  SELECT id, orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, payload
  FROM events ORDER BY id;
-- Carry the AUTOINCREMENT counter over, so an id is never reused even if the newest rows were gone.
DELETE FROM sqlite_sequence WHERE name = 'events_new';
INSERT INTO sqlite_sequence (name, seq) SELECT 'events_new', seq FROM sqlite_sequence WHERE name = 'events';

DROP TABLE events;
DROP TABLE workers;
DROP TABLE tasks;
ALTER TABLE tasks_new RENAME TO tasks;
ALTER TABLE workers_new RENAME TO workers;
ALTER TABLE events_new RENAME TO events;

CREATE INDEX workers_by_orchestration ON workers (orchestration_id);
CREATE INDEX workers_by_last_event    ON workers (last_event_id);
CREATE INDEX workers_active           ON workers (state)
  WHERE state IN ('queued', 'starting', 'running', 'waiting', 'idle');
CREATE UNIQUE INDEX one_leader        ON workers (orchestration_id) WHERE role = 'leader';
CREATE INDEX events_by_orchestration  ON events (orchestration_id, id);
CREATE INDEX tasks_by_last_event      ON tasks (last_event_id);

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
CREATE INDEX plan_versions_by_last_event ON plan_versions (last_event_id);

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
CREATE INDEX questions_by_last_event ON questions (last_event_id);
CREATE INDEX questions_open ON questions (orchestration_id) WHERE state = 'open';

CREATE TABLE leader_inbox (                       -- everything Orquestra tells the leader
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
CREATE INDEX leader_inbox_by_last_event ON leader_inbox (last_event_id);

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
CREATE INDEX checks_by_last_event ON checks (last_event_id);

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
CREATE INDEX review_summaries_by_last_event ON review_summaries (last_event_id);
