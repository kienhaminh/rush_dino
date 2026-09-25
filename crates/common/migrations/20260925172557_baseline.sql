-- RushDino schema baseline. Databases created before this baseline are backed
-- up and rebuilt by `db::open_and_migrate`; later changes add new migrations.

-- ---------------------------------------------------------------------------
-- Conversations and transcripts
-- ---------------------------------------------------------------------------

CREATE TABLE conversations (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'user',
  owner_id TEXT NOT NULL DEFAULT 'local',
  source TEXT NOT NULL,
  archived_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_conversations_owner_source_updated
  ON conversations(owner_id, source, updated_at DESC);

INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
VALUES ('desktop', 'Desktop', 'user', 'local', 'desktop',
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE messages (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  role TEXT NOT NULL,
  content TEXT NOT NULL,
  tool_calls TEXT,
  rich_content TEXT,
  thinking TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_messages_conversation_created
  ON messages(conversation_id, created_at);

CREATE TABLE tool_logs (
  id TEXT PRIMARY KEY,
  message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  tool_name TEXT NOT NULL,
  arguments TEXT NOT NULL,
  result TEXT NOT NULL,
  is_error INTEGER NOT NULL,
  duration_ms INTEGER,
  success INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL
);

CREATE TABLE usage_metrics (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  auth_method TEXT,
  prompt_tokens INTEGER NOT NULL,
  completion_tokens INTEGER NOT NULL,
  total_tokens INTEGER NOT NULL,
  ttft_ms INTEGER,
  total_ms INTEGER,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_usage_metrics_conversation_created
  ON usage_metrics(conversation_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- Assistant runs
-- ---------------------------------------------------------------------------

CREATE TABLE runtime_runs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  state TEXT NOT NULL,
  session_id TEXT,
  conversation_id TEXT,
  title TEXT NOT NULL,
  input_text TEXT,
  output_text TEXT,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  fallback_profile_id TEXT,
  queue_position INTEGER,
  active_tool TEXT,
  policy_decision TEXT NOT NULL DEFAULT 'allow',
  approval_state TEXT NOT NULL DEFAULT 'not_required',
  sandbox_state TEXT NOT NULL DEFAULT 'unknown',
  effective_scope TEXT NOT NULL DEFAULT 'workspace',
  reason TEXT,
  error TEXT,
  abort_requested INTEGER NOT NULL DEFAULT 0,
  source TEXT,
  trace_id TEXT,
  created_at TEXT NOT NULL,
  started_at TEXT,
  completed_at TEXT,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_runtime_runs_created ON runtime_runs(created_at DESC);
CREATE INDEX idx_runtime_runs_session_state
  ON runtime_runs(session_id, state, created_at DESC);
CREATE INDEX idx_runtime_runs_conversation_created
  ON runtime_runs(conversation_id, created_at DESC);

CREATE TABLE runtime_run_events (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
  event_type TEXT NOT NULL,
  state TEXT,
  tool_name TEXT,
  message TEXT,
  policy_decision TEXT NOT NULL DEFAULT 'allow',
  approval_state TEXT NOT NULL DEFAULT 'not_required',
  sandbox_state TEXT NOT NULL DEFAULT 'unknown',
  effective_scope TEXT NOT NULL DEFAULT 'workspace',
  reason TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_runtime_run_events_run_created
  ON runtime_run_events(run_id, created_at DESC);

CREATE TABLE runtime_logs (
  id TEXT PRIMARY KEY,
  level TEXT NOT NULL,
  target TEXT NOT NULL,
  message TEXT NOT NULL,
  fields TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_runtime_logs_created_at ON runtime_logs(created_at DESC);

CREATE TABLE sandbox_audit_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL,
  agent_id TEXT,
  ts DATETIME DEFAULT CURRENT_TIMESTAMP,
  category TEXT NOT NULL,
  decision TEXT NOT NULL,
  binary TEXT,
  destination TEXT,
  method TEXT,
  path TEXT,
  reason TEXT
);
CREATE INDEX idx_sandbox_audit_session ON sandbox_audit_log(session_id);
CREATE INDEX idx_sandbox_audit_ts ON sandbox_audit_log(ts);

-- ---------------------------------------------------------------------------
-- Agent team and scheduling
-- ---------------------------------------------------------------------------

CREATE TABLE agent_messages (
  id TEXT PRIMARY KEY,
  from_agent TEXT NOT NULL,
  to_agent TEXT NOT NULL,
  content TEXT NOT NULL,
  read INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'pending',
  reply_to_message_id TEXT,
  failure_reason TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_agent_messages_to
  ON agent_messages(to_agent, read, created_at DESC);
CREATE INDEX idx_agent_messages_pending
  ON agent_messages(to_agent, state, created_at DESC);

CREATE TABLE cron_jobs (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  schedule_kind TEXT NOT NULL,
  schedule_payload TEXT NOT NULL,
  timezone TEXT,
  target_kind TEXT NOT NULL,
  target_payload TEXT NOT NULL,
  work_id TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  reentrant INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'active',
  last_run_at TEXT,
  next_run_at TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_cron_jobs_next_run ON cron_jobs(enabled, next_run_at);

CREATE TABLE cron_job_runs (
  id TEXT PRIMARY KEY,
  job_id TEXT NOT NULL REFERENCES cron_jobs(id) ON DELETE CASCADE,
  status TEXT NOT NULL,
  trigger_kind TEXT NOT NULL,
  summary TEXT,
  error TEXT,
  session_id TEXT,
  work_id TEXT,
  started_at TEXT NOT NULL,
  completed_at TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_cron_job_runs_job_started
  ON cron_job_runs(job_id, started_at DESC);

-- ---------------------------------------------------------------------------
-- Knowledge graph
-- ---------------------------------------------------------------------------

CREATE TABLE kg_sources (
  id TEXT PRIMARY KEY,
  source_type TEXT NOT NULL,
  source_ref TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE(source_type, source_ref)
);

CREATE TABLE kg_entities (
  id TEXT PRIMARY KEY,
  canonical_name TEXT NOT NULL,
  normalized_name TEXT NOT NULL UNIQUE,
  entity_type TEXT,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL
);

CREATE TABLE kg_relations (
  id TEXT PRIMARY KEY,
  subject_entity_id TEXT NOT NULL REFERENCES kg_entities(id) ON DELETE CASCADE,
  predicate TEXT NOT NULL,
  object_entity_id TEXT NOT NULL REFERENCES kg_entities(id) ON DELETE CASCADE,
  confidence REAL NOT NULL,
  support_count INTEGER NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  UNIQUE(subject_entity_id, predicate, object_entity_id)
);
CREATE INDEX idx_kg_relations_last_seen ON kg_relations(last_seen_at DESC);

CREATE TABLE kg_relation_evidence (
  id TEXT PRIMARY KEY,
  relation_id TEXT NOT NULL REFERENCES kg_relations(id) ON DELETE CASCADE,
  source_id TEXT NOT NULL REFERENCES kg_sources(id) ON DELETE CASCADE,
  snippet TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_kg_evidence_relation ON kg_relation_evidence(relation_id);

-- ---------------------------------------------------------------------------
-- Durable workflows: Work state, receipts, events, budget and graph revisions
-- ---------------------------------------------------------------------------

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
    'queued', 'executing', 'waiting_for_input', 'cancelling',
    'unknown', 'completed', 'failed', 'cancelled'
  )),
  reason TEXT NOT NULL,
  work_version INTEGER NOT NULL CHECK (work_version > 0),
  event_cursor INTEGER NOT NULL CHECK (event_cursor > 0),
  revision_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (owner_id, work_id)
);
CREATE INDEX idx_works_owner_created ON works(owner_id, created_at DESC, work_id);
CREATE TRIGGER works_admission_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, conversation_id,
  admission_json, budget_limits_json, deadline_at
ON works
BEGIN
  SELECT RAISE(ABORT, 'work admission snapshot is immutable');
END;

-- Durable Work keeps conversation provenance for results and audit history.
CREATE TRIGGER conversations_restrict_work_delete
BEFORE DELETE ON conversations
WHEN EXISTS (SELECT 1 FROM works WHERE conversation_id = OLD.id)
BEGIN
  SELECT RAISE(ABORT, 'conversation is referenced by durable Work');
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

-- One transcript message per terminal or paused workflow event.
CREATE TABLE workflow_result_messages (
  work_id TEXT NOT NULL,
  event_cursor INTEGER NOT NULL,
  conversation_id TEXT NOT NULL,
  message_id TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  PRIMARY KEY (work_id, event_cursor),
  FOREIGN KEY (work_id, event_cursor) REFERENCES work_events(work_id, cursor)
);
