-- One script execution: its immutable source and input artifacts, the
-- limits it runs under, and what the worker reported. `completion` stays
-- null until the worker reports; a worker that ends without reporting is
-- described from its execution's exit.
CREATE TABLE command_scripts (
  execution_id TEXT PRIMARY KEY NOT NULL REFERENCES command_executions(id),
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  source_artifact_id TEXT NOT NULL,
  source_sha256 TEXT NOT NULL,
  input_artifact_id TEXT NOT NULL,
  limits TEXT NOT NULL,
  claimed_at TEXT,
  emitted TEXT NOT NULL DEFAULT '[]',
  output_bytes INTEGER NOT NULL DEFAULT 0,
  completion TEXT CHECK (completion IN ('returned', 'threw', 'limit', 'stalled')),
  reason TEXT,
  value TEXT,
  error TEXT,
  completed_at TEXT
);
