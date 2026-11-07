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
