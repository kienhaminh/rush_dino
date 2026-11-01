CREATE TABLE operator (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  operator_id TEXT NOT NULL UNIQUE
);

CREATE TABLE works (
  work_id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  command_id TEXT NOT NULL,
  request TEXT NOT NULL,
  objective TEXT,
  criteria_json TEXT NOT NULL,
  conversation_id TEXT,
  admission_json TEXT NOT NULL,
  budget_limits_json TEXT NOT NULL,
  deadline_at TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN (
    'queued', 'executing', 'waiting_for_input', 'cancelling', 'unknown', 'completed', 'failed',
    'cancelled'
  )),
  reason TEXT NOT NULL,
  work_version INTEGER NOT NULL CHECK (work_version > 0),
  event_cursor INTEGER NOT NULL CHECK (event_cursor > 0),
  revision_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  paused_at TEXT,
  UNIQUE (owner_id, work_id)
);

CREATE INDEX idx_works_owner_created ON works(owner_id, created_at DESC, work_id);

CREATE TRIGGER works_admission_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, conversation_id,
  admission_json, budget_limits_json
ON works
BEGIN
  SELECT RAISE(ABORT, 'work admission snapshot is immutable');
END;

CREATE TABLE work_command_receipts (
  receipt_id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  command_id TEXT NOT NULL,
  operation TEXT NOT NULL,
  payload_digest TEXT NOT NULL,
  verdict TEXT NOT NULL,
  response_json TEXT NOT NULL,
  committed_at TEXT NOT NULL,
  UNIQUE (owner_id, work_id, command_id),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE TRIGGER work_command_receipts_immutable
BEFORE UPDATE ON work_command_receipts
BEGIN
  SELECT RAISE(ABORT, 'work command receipts are immutable');
END;

CREATE TRIGGER work_command_receipts_durable
BEFORE DELETE ON work_command_receipts
BEGIN
  SELECT RAISE(ABORT, 'work command receipts are durable');
END;

CREATE TABLE work_events (
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  cursor INTEGER NOT NULL CHECK (cursor > 0),
  event_type TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (work_id, cursor),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE TRIGGER work_events_immutable
BEFORE UPDATE ON work_events
BEGIN
  SELECT RAISE(ABORT, 'work events are immutable');
END;

CREATE TRIGGER work_events_durable
BEFORE DELETE ON work_events
BEGIN
  SELECT RAISE(ABORT, 'work events are durable');
END;

CREATE TABLE work_budget_ledger (
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  reservation_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  planning INTEGER NOT NULL CHECK (planning IN (0, 1)),
  tokens_reserved INTEGER NOT NULL CHECK (tokens_reserved >= 0),
  estimated_cost_micro_usd INTEGER CHECK (estimated_cost_micro_usd IS NULL OR estimated_cost_micro_usd >= 0),
  process_slots INTEGER NOT NULL CHECK (process_slots >= 0),
  deadline_at TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('reserved', 'unknown', 'released', 'completed')),
  launched INTEGER CHECK (launched IS NULL OR launched IN (0, 1)),
  actual_tokens INTEGER CHECK (actual_tokens IS NULL OR actual_tokens >= 0),
  actual_cost_micro_usd INTEGER CHECK (actual_cost_micro_usd IS NULL OR actual_cost_micro_usd >= 0),
  usage_recorded_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (work_id, reservation_id),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id) ON DELETE RESTRICT
);

CREATE INDEX idx_work_budget_owner_work_status
  ON work_budget_ledger(owner_id, work_id, status);

CREATE TRIGGER work_budget_identity_immutable
BEFORE UPDATE OF owner_id, work_id, reservation_id, kind, planning, tokens_reserved,
  estimated_cost_micro_usd, process_slots, deadline_at, created_at
ON work_budget_ledger
BEGIN
  SELECT RAISE(ABORT, 'work budget reservation identity is immutable');
END;

CREATE TABLE workflow_revisions (
  revision_id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL CHECK (ordinal > 0),
  graph_json TEXT NOT NULL,
  graph_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE (work_id, ordinal),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id)
);

CREATE TRIGGER workflow_revisions_immutable BEFORE UPDATE ON workflow_revisions
BEGIN SELECT RAISE(ABORT, 'workflow revisions are immutable'); END;

CREATE TRIGGER workflow_revisions_durable BEFORE DELETE ON workflow_revisions
BEGIN SELECT RAISE(ABORT, 'workflow revisions are durable'); END;

CREATE TABLE workflow_attempts (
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
  UNIQUE (revision_id, node_id, ordinal),
  FOREIGN KEY (owner_id, work_id) REFERENCES works(owner_id, work_id),
  FOREIGN KEY (work_id, attempt_id) REFERENCES work_budget_ledger(work_id, reservation_id)
);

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

CREATE TABLE workflow_result_messages (
  work_id TEXT NOT NULL,
  event_cursor INTEGER NOT NULL,
  conversation_id TEXT NOT NULL,
  message_id TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  PRIMARY KEY (work_id, event_cursor),
  FOREIGN KEY (work_id, event_cursor) REFERENCES work_events(work_id, cursor)
);

CREATE TABLE project_workflows (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  work_id TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (project_id, work_id)
);

CREATE INDEX idx_project_workflows_project ON project_workflows(project_id, created_at DESC);

CREATE INDEX idx_project_workflows_work ON project_workflows(work_id);

CREATE TABLE work_project_context (
  work_id TEXT PRIMARY KEY REFERENCES works(work_id) ON DELETE CASCADE,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  agent_id TEXT
);
