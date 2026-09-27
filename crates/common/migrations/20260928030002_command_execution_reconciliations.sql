-- Append-only operator reconciliations of unknown executions. Each row keeps the
-- execution as it was, the validated evidence, the cost treatment and the result;
-- a reconciliation never launches anything.
CREATE TABLE command_execution_reconciliations (
  id TEXT PRIMARY KEY NOT NULL,
  execution_id TEXT NOT NULL REFERENCES command_executions(id),
  task_id TEXT NOT NULL,
  request_id TEXT NOT NULL UNIQUE,
  payload_digest TEXT NOT NULL,
  resolver TEXT NOT NULL,
  disposition TEXT NOT NULL CHECK (disposition IN ('confirmed_success', 'confirmed_failure', 'abandoned')),
  outcome TEXT NOT NULL CHECK (outcome IN ('confirmed_success', 'confirmed_failure', 'abandoned_unknown')),
  expected_version INTEGER NOT NULL,
  prior_state TEXT NOT NULL,
  prior TEXT NOT NULL,
  resulting_state TEXT NOT NULL,
  evidence TEXT NOT NULL,
  cost TEXT NOT NULL,
  note TEXT,
  result TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_command_execution_reconciliations_execution
  ON command_execution_reconciliations(execution_id, created_at);
