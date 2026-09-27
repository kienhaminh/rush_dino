-- One `execution.verify` of a task: the pinned checks it ran, the outcome
-- and, when verified, the receipt. Settled rows never change.
CREATE TABLE command_verifications (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  request_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL,
  task_version INTEGER NOT NULL,
  criteria_version INTEGER NOT NULL,
  checks_sha256 TEXT,
  state TEXT NOT NULL CHECK (state IN ('running', 'passed', 'failed')),
  outcome TEXT,
  task_state TEXT,
  snapshots TEXT NOT NULL DEFAULT '[]',
  target_after TEXT NOT NULL DEFAULT '[]',
  detail TEXT,
  receipt TEXT,
  receipt_sha256 TEXT,
  receipt_artifact_id TEXT REFERENCES command_artifacts(id),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  UNIQUE (task_id, request_id)
);
CREATE INDEX idx_command_verifications_task ON command_verifications(task_id, created_at);
CREATE INDEX idx_command_verifications_state ON command_verifications(state);
CREATE TRIGGER command_verifications_settled BEFORE UPDATE ON command_verifications
WHEN OLD.state != 'running'
BEGIN
  SELECT RAISE(ABORT, 'settled verifications are immutable');
END;
