-- Executions gain `cancel_requested`: a stop has been asked for and the
-- domain is not yet confirmed stopped. SQLite cannot alter a CHECK, so the
-- table is rebuilt with its rows, columns and index unchanged.
CREATE TABLE command_executions_next (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  invocation_id TEXT NOT NULL,
  request_id TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('process')),
  state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'cancel_requested', 'succeeded', 'failed', 'expired', 'cancelled', 'unknown')),
  version INTEGER NOT NULL DEFAULT 1,
  workspace_id TEXT NOT NULL,
  argv TEXT NOT NULL,
  cwd TEXT NOT NULL,
  env_names TEXT NOT NULL,
  timeout_ms INTEGER NOT NULL,
  deadline_at TEXT NOT NULL,
  output_max_bytes INTEGER NOT NULL,
  server_boot TEXT NOT NULL,
  domain_id TEXT,
  supervisor_boot TEXT,
  policy_sha256 TEXT,
  grant_sha256 TEXT,
  helper_sha256 TEXT,
  launch TEXT,
  exit_code INTEGER,
  exit_signal INTEGER,
  stop_reason TEXT,
  cleanup TEXT,
  stdout_bytes INTEGER NOT NULL DEFAULT 0,
  stderr_bytes INTEGER NOT NULL DEFAULT 0,
  output_truncated INTEGER NOT NULL DEFAULT 0 CHECK (output_truncated IN (0, 1)),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  updated_at TEXT NOT NULL,
  UNIQUE (task_id, request_id)
);
INSERT INTO command_executions_next SELECT * FROM command_executions;
DROP TABLE command_executions;
ALTER TABLE command_executions_next RENAME TO command_executions;
CREATE INDEX idx_command_executions_state ON command_executions(state, server_boot);
