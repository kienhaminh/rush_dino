-- Executions gain kind `script`: a bounded worker domain running one
-- composed script. SQLite cannot alter a CHECK, so the table is rebuilt
-- with its rows, columns and index unchanged. Foreign keys are checked at
-- commit, once the rows are back under the original name, so session inputs
-- keep their references.
PRAGMA defer_foreign_keys = ON;
CREATE TABLE command_executions_rows AS SELECT * FROM command_executions;
DROP TABLE command_executions;
CREATE TABLE command_executions (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  invocation_id TEXT NOT NULL,
  request_id TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('process', 'script')),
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
  mode TEXT NOT NULL DEFAULT 'oneshot' CHECK (mode IN ('oneshot', 'session')),
  session_id TEXT,
  input_sequence INTEGER NOT NULL DEFAULT 0,
  input_bytes INTEGER NOT NULL DEFAULT 0,
  input_closed INTEGER NOT NULL DEFAULT 0 CHECK (input_closed IN (0, 1)),
  stop_requested_at TEXT,
  stop_detail TEXT,
  stop_evidence TEXT,
  UNIQUE (task_id, request_id)
);
INSERT INTO command_executions SELECT * FROM command_executions_rows;
DROP TABLE command_executions_rows;
CREATE INDEX idx_command_executions_state ON command_executions(state, server_boot);
