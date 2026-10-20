-- Dreams and their checkpoints (ADR 0035, #315). A scope is `global` or a Project id; one
-- dream of a scope runs at a time. A checkpoint holds the last message, tool invocation and
-- Observation each stage of the scope's dreams has finished with, by rowid or sequence.
CREATE TABLE dream_runs (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  trigger TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
  status TEXT NOT NULL CHECK (status IN (
    'running', 'completed', 'skipped', 'stopped', 'deferred', 'failed', 'interrupted'
  )),
  detail TEXT,
  observations INTEGER NOT NULL DEFAULT 0,
  operations INTEGER NOT NULL DEFAULT 0,
  tokens INTEGER NOT NULL DEFAULT 0,
  trace_id TEXT,
  started_at TEXT NOT NULL,
  finished_at TEXT
);

CREATE INDEX idx_dream_runs_scope_started ON dream_runs(scope, started_at DESC);
CREATE UNIQUE INDEX idx_dream_runs_one_running ON dream_runs(scope) WHERE status = 'running';

CREATE TABLE dream_checkpoints (
  scope TEXT PRIMARY KEY,
  message_rowid INTEGER NOT NULL DEFAULT 0,
  tool_rowid INTEGER NOT NULL DEFAULT 0,
  observation_sequence INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
);
