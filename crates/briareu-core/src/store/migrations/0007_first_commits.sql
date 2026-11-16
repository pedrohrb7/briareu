-- First commits Briareu made at the user's request (apply-to-my-folder, addendum 2026-11-15).
-- Never the identity. No down migration: restore briareu.sqlite3.bak-v6.
-- Outside the log's entry rule on purpose: a note belongs to no orchestration or worker until
-- the first orchestration on its folder claims it, and no client subscribes to it.
CREATE TABLE first_commits (
  id               TEXT PRIMARY KEY,
  folder           TEXT NOT NULL,                     -- canonical top folder
  commit_id        TEXT NOT NULL,
  branch           TEXT NOT NULL,
  files            INTEGER NOT NULL,
  made_at          INTEGER NOT NULL,
  orchestration_id TEXT REFERENCES orchestrations (id),  -- the first orchestration that shows it
  claimed_at       INTEGER,
  UNIQUE (folder, commit_id)
);
CREATE INDEX first_commits_unclaimed ON first_commits (folder) WHERE orchestration_id IS NULL;
