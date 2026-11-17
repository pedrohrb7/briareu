-- Agent configuration. No down migration: restore briareu.sqlite3.bak-v7 and install the previous build.
ALTER TABLE orchestrations ADD COLUMN workers_config TEXT NOT NULL DEFAULT 'isolated'
  CHECK (workers_config IN ('isolated', 'mine'));          -- rule 4, never updated
ALTER TABLE orchestrations ADD COLUMN leader_config TEXT
  CHECK (leader_config IN ('isolated', 'mine'));           -- NULL in manual mode, never updated
UPDATE orchestrations SET leader_config = 'isolated' WHERE mode = 'leader';
ALTER TABLE workers ADD COLUMN loaded TEXT;                -- JSON LoadedConfig, the newest report; NULL until reported
CREATE TABLE preferences (                                 -- user choices for new orchestrations; outside the log
  key        TEXT PRIMARY KEY,
  value      TEXT NOT NULL,                                -- JSON
  updated_at INTEGER NOT NULL
);
