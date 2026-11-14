-- Repository check notices. No down migration: restore briareu.sqlite3.bak-v4 and install the previous build.
CREATE TABLE notices_new (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),
  kind             TEXT NOT NULL CHECK (kind IN ('conflict_markers', 'git_remote_command',
                                                 'repository_changed', 'repository_unchecked')),
  apply_id         TEXT REFERENCES applies (id),
  body             TEXT NOT NULL,
  created_at       INTEGER NOT NULL,
  dismissed_at     INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0
);
INSERT INTO notices_new (id, orchestration_id, worker_id, kind, apply_id, body, created_at, dismissed_at, last_event_id)
  SELECT id, orchestration_id, worker_id, kind, apply_id, body, created_at, dismissed_at, last_event_id FROM notices;
DROP TABLE notices;
ALTER TABLE notices_new RENAME TO notices;
CREATE INDEX notices_by_last_event ON notices (last_event_id);
CREATE INDEX notices_open ON notices (orchestration_id) WHERE dismissed_at IS NULL;
