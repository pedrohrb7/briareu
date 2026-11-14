-- Apply to my folder. No down migration: restore briareu.sqlite3.bak-v3 and install the previous build.
ALTER TABLE orchestrations ADD COLUMN allow_git_remotes INTEGER NOT NULL DEFAULT 0
  CHECK (allow_git_remotes IN (0, 1));                -- rule 2c, never updated
-- merged_at and merge_commit stay: history of orchestrations merged before this feature.

CREATE TABLE applies (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  seq              INTEGER NOT NULL,                  -- 1-based per orchestration
  source           TEXT NOT NULL CHECK (source IN ('orchestration', 'worker')),
  worker_id        TEXT REFERENCES workers (id),      -- the worker of a manual apply
  folder           TEXT NOT NULL,                     -- repo_path at apply time
  folder_head      TEXT,                              -- HEAD before the apply; NULL when unborn
  folder_branch    TEXT,                              -- NULL when detached
  from_commit      TEXT NOT NULL,
  to_commit        TEXT,                              -- NULL for a manual worktree snapshot without a branch commit
  included_uncommitted INTEGER NOT NULL DEFAULT 0,    -- manual: worktree files beyond the branch tip
  mode             TEXT NOT NULL CHECK (mode IN ('clean', 'conflict_markers')),
  state            TEXT NOT NULL CHECK (state IN ('applying', 'applied', 'rolled_back', 'undoing', 'undone')),
  subtasks         TEXT NOT NULL,                     -- JSON AppliedSubtask[]
  files            TEXT NOT NULL,                     -- JSON AppliedFile[]
  rollback         TEXT,                              -- JSON RollbackReport
  undo_report      TEXT,                              -- JSON UndoReport
  snapshot_dir     TEXT NOT NULL,
  snapshot_pruned  INTEGER NOT NULL DEFAULT 0,
  created_at       INTEGER NOT NULL,
  applied_at       INTEGER,
  undone_at        INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, seq)
);
CREATE INDEX applies_by_last_event ON applies (last_event_id);
CREATE UNIQUE INDEX one_apply_in_flight ON applies (orchestration_id)
  WHERE state IN ('applying', 'undoing');

CREATE TABLE notices (                                -- items that stay in Needs you until dismissed
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),  -- the row whose log has the entry
  kind             TEXT NOT NULL CHECK (kind IN ('conflict_markers', 'git_remote_command')),
  apply_id         TEXT REFERENCES applies (id),
  body             TEXT NOT NULL,                     -- JSON NoticeBody
  created_at       INTEGER NOT NULL,
  dismissed_at     INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX notices_by_last_event ON notices (last_event_id);
CREATE INDEX notices_open ON notices (orchestration_id) WHERE dismissed_at IS NULL;
