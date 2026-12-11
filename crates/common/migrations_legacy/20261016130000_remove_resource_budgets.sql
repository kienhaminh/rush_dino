-- Remove resource budgeting (ADR 0033): the daily USD caps, the spend ledger,
-- Project caps and the Workflow reservation ledger. Attempt limits now count
-- workflow_attempts rows, so workflow_attempts loses its ledger foreign key.
-- workflow_script_bindings references workflow_attempts and is rebuilt with it;
-- pointing the new bindings table at the new attempts table keeps every
-- foreign key satisfied at commit.

DROP INDEX idx_spend_ledger_day_status;
DROP INDEX idx_spend_ledger_day_project;
DROP TABLE spend_ledger;

DROP TABLE project_limits;

CREATE TABLE workflow_attempts_new (
  attempt_id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  revision_id TEXT NOT NULL REFERENCES workflow_revisions(revision_id),
  node_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL CHECK (ordinal > 0),
  status TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'unknown')),
  input_json TEXT NOT NULL,
  output TEXT,
  error TEXT,
  output_digest TEXT,
  started_at TEXT NOT NULL,
  completed_at TEXT,
  node_validation_json TEXT
    CHECK (node_validation_json IS NULL OR json_valid(node_validation_json)),
  UNIQUE (revision_id, node_id, ordinal),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id)
);

CREATE TABLE workflow_script_bindings_new (
  attempt_id TEXT NOT NULL REFERENCES workflow_attempts_new(attempt_id) ON DELETE RESTRICT,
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

INSERT INTO workflow_attempts_new (
  attempt_id, owner_id, work_id, revision_id, node_id, ordinal, status, input_json,
  output, error, output_digest, started_at, completed_at, node_validation_json
)
SELECT attempt_id, owner_id, work_id, revision_id, node_id, ordinal, status, input_json,
  output, error, output_digest, started_at, completed_at, node_validation_json
FROM workflow_attempts;

INSERT INTO workflow_script_bindings_new (
  attempt_id, owner_id, work_id, stage, project_id, task_id, request_id, source,
  source_sha256, input_json, input_sha256, execution_id, state, outcome_json,
  created_at, updated_at
)
SELECT attempt_id, owner_id, work_id, stage, project_id, task_id, request_id, source,
  source_sha256, input_json, input_sha256, execution_id, state, outcome_json,
  created_at, updated_at
FROM workflow_script_bindings;

-- DROP TABLE runs no triggers, so the durable-delete guards do not fire.
DROP TABLE workflow_script_bindings;
DROP TABLE workflow_attempts;
DROP INDEX idx_work_budget_owner_work_status;
DROP TRIGGER work_budget_identity_immutable;
DROP TABLE work_budget_ledger;

ALTER TABLE workflow_attempts_new RENAME TO workflow_attempts;
ALTER TABLE workflow_script_bindings_new RENAME TO workflow_script_bindings;

CREATE UNIQUE INDEX idx_workflow_attempts_active_node
  ON workflow_attempts(revision_id, node_id) WHERE status IN ('running', 'unknown');

CREATE TRIGGER workflow_attempt_identity_immutable
BEFORE UPDATE OF attempt_id, owner_id, work_id, revision_id, node_id, ordinal, input_json, started_at
ON workflow_attempts
BEGIN SELECT RAISE(ABORT, 'workflow attempt identity is immutable'); END;

CREATE TRIGGER workflow_attempt_terminal_immutable BEFORE UPDATE ON workflow_attempts
WHEN OLD.status IN ('succeeded', 'failed')
BEGIN SELECT RAISE(ABORT, 'workflow attempt result is immutable'); END;

CREATE TRIGGER workflow_attempts_durable BEFORE DELETE ON workflow_attempts
BEGIN SELECT RAISE(ABORT, 'workflow attempts are durable'); END;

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
