CREATE TABLE workflow_script_bindings (
  attempt_id TEXT NOT NULL REFERENCES workflow_attempts(attempt_id) ON DELETE RESTRICT,
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  stage TEXT NOT NULL,
  project_id TEXT NOT NULL,
  task_id TEXT NOT NULL UNIQUE REFERENCES command_tasks(id) ON DELETE RESTRICT,
  request_id TEXT NOT NULL,
  source TEXT NOT NULL,
  source_sha256 TEXT NOT NULL,
  input_json TEXT NOT NULL,
  input_sha256 TEXT NOT NULL,
  execution_id TEXT REFERENCES command_executions(id) ON DELETE RESTRICT,
  state TEXT NOT NULL CHECK (state IN (
    'prepared', 'running', 'succeeded', 'failed', 'unknown', 'cancel_requested', 'cancelled'
  )),
  outcome_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (attempt_id, stage),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE INDEX idx_workflow_script_bindings_work
  ON workflow_script_bindings(work_id, attempt_id, created_at);

CREATE INDEX idx_workflow_script_bindings_task
  ON workflow_script_bindings(task_id, state);

CREATE TRIGGER workflow_script_bindings_identity_immutable
BEFORE UPDATE OF attempt_id, owner_id, work_id, stage, project_id, task_id, request_id,
  source, source_sha256, input_json, input_sha256, created_at
ON workflow_script_bindings
BEGIN
  SELECT RAISE(ABORT, 'workflow script binding identity is immutable');
END;

CREATE TRIGGER workflow_script_bindings_durable
BEFORE DELETE ON workflow_script_bindings
BEGIN
  SELECT RAISE(ABORT, 'workflow script bindings are durable');
END;
