-- Code diffs: the commit a worker's result ended on. No down migration: restore
-- briareu.sqlite3.bak-v5.
ALTER TABLE workers ADD COLUMN result_commit TEXT;             -- worktree HEAD after step 9; NULL before v6 or when unreadable
ALTER TABLE workers ADD COLUMN result_uncommitted INTEGER NOT NULL DEFAULT 0
  CHECK (result_uncommitted IN (0, 1));                        -- the worktree held changes beyond result_commit (manual)
