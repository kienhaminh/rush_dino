CREATE TABLE command_executions (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  invocation_id TEXT NOT NULL,
  request_id TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('process', 'script')),
  state TEXT NOT NULL CHECK (state IN (
    'queued', 'running', 'cancel_requested', 'succeeded', 'failed', 'expired', 'cancelled',
    'unknown'
  )),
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
  outcome TEXT CHECK (outcome IS NULL OR outcome IN (
    'confirmed_success', 'confirmed_failure', 'abandoned_unknown'
  )),
  UNIQUE (task_id, request_id)
);

CREATE INDEX idx_command_executions_state ON command_executions(state, server_boot);

CREATE TRIGGER command_events_execution_created AFTER INSERT ON command_executions
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, invocation_id,
    request_id, state, detail, trace_id, span_id, parent_span_id, created_at)
  VALUES (NEW.task_id, 'execution.state', NEW.id,
    (SELECT c.execution_id FROM command_script_calls c
     JOIN command_executions x ON x.id = c.execution_id
     WHERE c.request_id = NEW.request_id AND x.task_id = NEW.task_id
     ORDER BY c.created_at DESC LIMIT 1),
    NEW.invocation_id, NEW.request_id, NEW.state,
    json_object('kind', NEW.kind, 'mode', NEW.mode, 'state', NEW.state, 'version', NEW.version,
      'outcome', NEW.outcome, 'cleanup', NEW.cleanup, 'stopReason', NEW.stop_reason,
      'stopRequestedAt', NEW.stop_requested_at, 'exitCode', NEW.exit_code,
      'exitSignal', NEW.exit_signal, 'launch', CASE WHEN json_valid(NEW.launch) THEN json_extract(NEW.launch, '$.outcome') END,
      'deadlineAt', NEW.deadline_at, 'backend', 'process_supervisor',
      'policySha256', NEW.policy_sha256, 'grantSha256', NEW.grant_sha256,
      'helperSha256', NEW.helper_sha256, 'outputTruncated', NEW.output_truncated,
      'stopEvidence', json(CASE WHEN json_valid(NEW.stop_evidence) THEN NEW.stop_evidence END)),
    (SELECT trace_id FROM command_events
     WHERE invocation_id = NEW.invocation_id AND kind = 'command.started'),
    NEW.id, NEW.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;

CREATE TRIGGER command_events_execution_changed AFTER UPDATE ON command_executions
WHEN NEW.version <> OLD.version OR NEW.state <> OLD.state
  OR NEW.cleanup IS NOT OLD.cleanup OR NEW.stop_requested_at IS NOT OLD.stop_requested_at
  OR NEW.outcome IS NOT OLD.outcome
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, invocation_id,
    request_id, state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT NEW.task_id, 'execution.state', NEW.id, first.parent_execution_id, NEW.invocation_id,
    NEW.request_id, NEW.state,
    json_object('kind', NEW.kind, 'mode', NEW.mode, 'state', NEW.state, 'version', NEW.version,
      'outcome', NEW.outcome, 'cleanup', NEW.cleanup, 'stopReason', NEW.stop_reason,
      'stopRequestedAt', NEW.stop_requested_at, 'exitCode', NEW.exit_code,
      'exitSignal', NEW.exit_signal, 'launch', CASE WHEN json_valid(NEW.launch) THEN json_extract(NEW.launch, '$.outcome') END,
      'deadlineAt', NEW.deadline_at, 'backend', 'process_supervisor',
      'policySha256', NEW.policy_sha256, 'grantSha256', NEW.grant_sha256,
      'helperSha256', NEW.helper_sha256, 'outputTruncated', NEW.output_truncated,
      'stopEvidence', json(CASE WHEN json_valid(NEW.stop_evidence) THEN NEW.stop_evidence END)),
    first.trace_id, NEW.id, NEW.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT
      (SELECT parent_execution_id FROM command_events
       WHERE execution_id = NEW.id AND kind = 'execution.state' ORDER BY cursor LIMIT 1)
        AS parent_execution_id,
      (SELECT trace_id FROM command_events
       WHERE execution_id = NEW.id AND kind = 'execution.state' ORDER BY cursor LIMIT 1)
        AS trace_id
  ) first;
END;

CREATE TABLE command_execution_inputs (
  execution_id TEXT NOT NULL REFERENCES command_executions(id),
  sequence INTEGER NOT NULL CHECK (sequence > 0),
  request_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'delivered', 'rejected')),
  data BLOB NOT NULL,
  sha256 TEXT NOT NULL,
  close_input INTEGER NOT NULL CHECK (close_input IN (0, 1)),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  PRIMARY KEY (execution_id, request_id)
);

CREATE UNIQUE INDEX idx_command_execution_inputs_sequence
  ON command_execution_inputs(execution_id, sequence) WHERE state != 'rejected';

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

CREATE TABLE command_script_calls (
  execution_id TEXT NOT NULL REFERENCES command_scripts(execution_id),
  sequence INTEGER NOT NULL CHECK (sequence > 0),
  request_id TEXT NOT NULL,
  command_id TEXT NOT NULL,
  status TEXT NOT NULL,
  error_code TEXT,
  invocation_id TEXT,
  child_execution_id TEXT,
  replayed INTEGER NOT NULL DEFAULT 0 CHECK (replayed IN (0, 1)),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  recovered TEXT,
  PRIMARY KEY (execution_id, sequence)
);

CREATE INDEX idx_command_script_calls_request ON command_script_calls(request_id);

CREATE TRIGGER command_events_script_call_recorded AFTER INSERT ON command_script_calls
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, invocation_id,
    request_id, command_id, state, detail, trace_id, span_id, created_at)
  SELECT x.task_id, 'script.call', NEW.child_execution_id, NEW.execution_id, NEW.invocation_id,
    NEW.request_id, NEW.command_id, NEW.status,
    json_object('sequence', NEW.sequence, 'commandId', NEW.command_id, 'status', NEW.status,
      'errorCode', NEW.error_code, 'childExecutionId', NEW.child_execution_id,
      'invocationId', NEW.invocation_id,
      'replayed', json(CASE WHEN NEW.replayed THEN 'true' ELSE 'false' END),
      'recovered', NEW.recovered),
    (SELECT trace_id FROM command_events
     WHERE execution_id = NEW.execution_id AND kind = 'execution.state' ORDER BY cursor LIMIT 1),
    NEW.execution_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM command_executions x WHERE x.id = NEW.execution_id;
END;

CREATE TRIGGER command_events_script_call_settled AFTER UPDATE ON command_script_calls
WHEN NEW.status IS NOT OLD.status OR NEW.recovered IS NOT OLD.recovered
  OR NEW.child_execution_id IS NOT OLD.child_execution_id
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, invocation_id,
    request_id, command_id, state, detail, trace_id, span_id, created_at)
  SELECT x.task_id, 'script.call', NEW.child_execution_id, NEW.execution_id, NEW.invocation_id,
    NEW.request_id, NEW.command_id, NEW.status,
    json_object('sequence', NEW.sequence, 'commandId', NEW.command_id, 'status', NEW.status,
      'errorCode', NEW.error_code, 'childExecutionId', NEW.child_execution_id,
      'invocationId', NEW.invocation_id,
      'replayed', json(CASE WHEN NEW.replayed THEN 'true' ELSE 'false' END),
      'recovered', NEW.recovered),
    (SELECT trace_id FROM command_events
     WHERE execution_id = NEW.execution_id AND kind = 'execution.state' ORDER BY cursor LIMIT 1),
    NEW.execution_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM command_executions x WHERE x.id = NEW.execution_id;
END;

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

CREATE TRIGGER command_events_execution_reconciled AFTER INSERT ON command_execution_reconciliations
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, request_id,
    state, detail, trace_id, span_id, created_at)
  SELECT NEW.task_id, 'execution.reconciled', NEW.execution_id, s.parent_execution_id,
    NEW.request_id, NEW.resulting_state,
    json_object('reconciliationId', NEW.id, 'disposition', NEW.disposition,
      'outcome', NEW.outcome, 'resolver', NEW.resolver, 'priorState', NEW.prior_state,
      'resultingState', NEW.resulting_state, 'expectedVersion', NEW.expected_version),
    s.trace_id, NEW.execution_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT
      (SELECT parent_execution_id FROM command_events
       WHERE execution_id = NEW.execution_id AND kind = 'execution.state' ORDER BY cursor LIMIT 1)
        AS parent_execution_id,
      (SELECT trace_id FROM command_events
       WHERE execution_id = NEW.execution_id AND kind = 'execution.state' ORDER BY cursor LIMIT 1)
        AS trace_id
  ) s;
END;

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

CREATE TRIGGER command_events_verification_started AFTER INSERT ON command_verifications
BEGIN
  INSERT INTO command_events (task_id, kind, invocation_id, request_id, command_id, state,
    detail, trace_id, span_id, parent_span_id, created_at)
  SELECT NEW.task_id, 'verification.started', NEW.invocation_id, NEW.request_id,
    'execution.verify', NEW.state,
    json_object('verificationId', NEW.id, 'taskVersion', NEW.task_version,
      'criteriaVersion', NEW.criteria_version, 'checksSha256', NEW.checks_sha256),
    s.trace_id, NEW.id, NEW.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT COALESCE(
      (SELECT trace_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started'),
      (SELECT r.trace_id FROM runtime_runs r JOIN command_tasks t ON t.run_id = r.id
       WHERE t.id = NEW.task_id)) AS trace_id) s;
END;

CREATE TRIGGER command_events_verification_finished AFTER UPDATE OF state ON command_verifications
WHEN OLD.state = 'running' AND NEW.state <> 'running'
BEGIN
  INSERT INTO command_events (task_id, kind, invocation_id, request_id, command_id, state,
    detail, trace_id, span_id, parent_span_id, created_at)
  VALUES (NEW.task_id, 'verification.finished', NEW.invocation_id, NEW.request_id,
    'execution.verify', NEW.state,
    json_object('verificationId', NEW.id, 'outcome', NEW.outcome, 'taskState', NEW.task_state,
      'taskVersion', NEW.task_version, 'receiptSha256', NEW.receipt_sha256,
      'receiptArtifactId', NEW.receipt_artifact_id),
    (SELECT trace_id FROM command_events WHERE span_id = NEW.id AND kind = 'verification.started'),
    NEW.id, NEW.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;

CREATE TABLE command_verification_checks (
  verification_id TEXT NOT NULL REFERENCES command_verifications(id),
  check_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  criterion TEXT NOT NULL,
  evaluator TEXT NOT NULL CHECK (evaluator IN ('deterministic', 'semantic')),
  criteria_version INTEGER NOT NULL,
  command_sha256 TEXT,
  workspace_id TEXT,
  snapshot_id TEXT REFERENCES command_workspace_snapshots(id),
  snapshot_sha256 TEXT,
  execution_id TEXT,
  invocation_id TEXT,
  result TEXT NOT NULL CHECK (result IN ('running', 'passed', 'failed', 'incomplete', 'unavailable')),
  exit_code INTEGER,
  detail TEXT,
  evidence_artifact_id TEXT REFERENCES command_artifacts(id),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  PRIMARY KEY (verification_id, check_id)
);

CREATE TRIGGER command_verification_checks_settled BEFORE UPDATE ON command_verification_checks
WHEN OLD.result != 'running'
BEGIN
  SELECT RAISE(ABORT, 'settled check results are immutable');
END;

CREATE TRIGGER command_events_verification_check_recorded AFTER INSERT ON command_verification_checks
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, invocation_id, request_id, command_id,
    state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT v.task_id, 'verification.check', NEW.execution_id, v.invocation_id, v.request_id,
    'execution.verify', NEW.result,
    json_object('verificationId', NEW.verification_id, 'checkId', NEW.check_id, 'seq', NEW.seq,
      'evaluator', NEW.evaluator, 'criteriaVersion', NEW.criteria_version, 'result', NEW.result,
      'commandSha256', NEW.command_sha256, 'snapshotSha256', NEW.snapshot_sha256,
      'exitCode', NEW.exit_code, 'evidenceArtifactId', NEW.evidence_artifact_id),
    (SELECT trace_id FROM command_events WHERE span_id = v.id AND kind = 'verification.started'),
    v.id, v.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM command_verifications v WHERE v.id = NEW.verification_id;
END;

CREATE TRIGGER command_events_verification_check_changed AFTER UPDATE ON command_verification_checks
WHEN NEW.result IS NOT OLD.result OR NEW.execution_id IS NOT OLD.execution_id
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, invocation_id, request_id, command_id,
    state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT v.task_id, 'verification.check', NEW.execution_id, v.invocation_id, v.request_id,
    'execution.verify', NEW.result,
    json_object('verificationId', NEW.verification_id, 'checkId', NEW.check_id, 'seq', NEW.seq,
      'evaluator', NEW.evaluator, 'criteriaVersion', NEW.criteria_version, 'result', NEW.result,
      'commandSha256', NEW.command_sha256, 'snapshotSha256', NEW.snapshot_sha256,
      'exitCode', NEW.exit_code, 'evidenceArtifactId', NEW.evidence_artifact_id),
    (SELECT trace_id FROM command_events WHERE span_id = v.id AND kind = 'verification.started'),
    v.id, v.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM command_verifications v WHERE v.id = NEW.verification_id;
END;
