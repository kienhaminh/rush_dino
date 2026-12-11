CREATE TABLE command_tasks (
  id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  run_id TEXT NOT NULL UNIQUE,
  admitted_by TEXT NOT NULL CHECK (admitted_by IN ('operator', 'broker')),
  objective TEXT NOT NULL,
  mode TEXT NOT NULL CHECK (mode IN ('reasoning', 'observe', 'auto')),
  checks TEXT NOT NULL DEFAULT '[]',
  candidates TEXT NOT NULL DEFAULT '[]',
  state TEXT NOT NULL CHECK (state IN (
    'queued', 'running', 'awaiting_agent', 'verifying', 'cancel_requested',
    'succeeded', 'failed', 'cancelled', 'expired', 'unknown'
  )),
  version INTEGER NOT NULL DEFAULT 1,
  max_admissions INTEGER NOT NULL CHECK (max_admissions > 0),
  admissions_used INTEGER NOT NULL DEFAULT 0 CHECK (admissions_used >= 0 AND admissions_used <= max_admissions),
  deadline_at TEXT NOT NULL,
  catalog_version INTEGER NOT NULL,
  catalog_hash TEXT NOT NULL,
  epoch_id TEXT REFERENCES prompt_epochs(id),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  interrupted_at TEXT,
  checks_sha256 TEXT,
  criteria_version INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX idx_command_tasks_project ON command_tasks(project_id, created_at);

CREATE TRIGGER command_tasks_checks_pinned BEFORE UPDATE OF checks, checks_sha256, criteria_version ON command_tasks
BEGIN
  SELECT RAISE(ABORT, 'pinned task checks are immutable');
END;

CREATE TRIGGER command_events_task_state AFTER UPDATE OF state ON command_tasks
WHEN NEW.state <> OLD.state
BEGIN
  INSERT INTO command_events (task_id, kind, state, detail, trace_id, created_at)
  VALUES (NEW.id, 'task.state', NEW.state,
    json_object('state', NEW.state, 'priorState', OLD.state, 'version', NEW.version),
    (SELECT trace_id FROM runtime_runs WHERE id = NEW.run_id),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;

CREATE TABLE command_task_grants (
  task_id TEXT PRIMARY KEY NOT NULL REFERENCES command_tasks(id) ON DELETE CASCADE,
  capabilities TEXT NOT NULL,
  version INTEGER NOT NULL DEFAULT 1,
  token_digest TEXT UNIQUE,
  token_version INTEGER NOT NULL DEFAULT 0,
  expires_at TEXT NOT NULL,
  revoked_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE command_task_admissions (
  principal TEXT NOT NULL,
  request_id TEXT NOT NULL,
  payload_digest TEXT NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  run_id TEXT NOT NULL,
  receipt TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (principal, request_id)
);

CREATE TABLE command_invocations (
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  request_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL UNIQUE,
  command_id TEXT NOT NULL,
  contract_version INTEGER NOT NULL,
  payload_digest TEXT NOT NULL,
  principal TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('admitted', 'settled')),
  result TEXT,
  created_at TEXT NOT NULL,
  settled_at TEXT,
  effect TEXT,
  trace_id TEXT,
  parent_span_id TEXT,
  PRIMARY KEY (task_id, request_id)
);

CREATE TRIGGER command_events_invocation_started AFTER INSERT ON command_invocations
BEGIN
  INSERT INTO command_events (task_id, kind, parent_execution_id, invocation_id, request_id,
    command_id, state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT NEW.task_id, 'command.started', p.script, NEW.invocation_id, NEW.request_id,
    NEW.command_id, 'admitted',
    json_object('commandId', NEW.command_id, 'contractVersion', NEW.contract_version,
      'principal', NEW.principal),
    CASE WHEN NEW.trace_id IS NOT NULL THEN NEW.trace_id
         WHEN p.script IS NOT NULL THEN p.script_trace
         ELSE p.run_trace END,
    NEW.invocation_id,
    CASE WHEN NEW.trace_id IS NOT NULL THEN NEW.parent_span_id
         WHEN p.script IS NOT NULL THEN p.script
         ELSE (SELECT s.span_id FROM trace_spans s
               WHERE s.trace_id = p.run_trace AND s.parent_span_id IS NULL
               ORDER BY s.started_at LIMIT 1) END,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (
    SELECT q.script, q.run_trace,
      (SELECT e.trace_id FROM command_events e
       WHERE e.execution_id = q.script AND e.kind = 'execution.state'
       ORDER BY e.cursor LIMIT 1) AS script_trace
    FROM (
      SELECT
        (SELECT c.execution_id FROM command_script_calls c
         JOIN command_executions x ON x.id = c.execution_id
         WHERE c.request_id = NEW.request_id AND x.task_id = NEW.task_id
         ORDER BY c.created_at DESC LIMIT 1) AS script,
        (SELECT r.trace_id FROM runtime_runs r JOIN command_tasks t ON t.run_id = r.id
         WHERE t.id = NEW.task_id) AS run_trace
    ) q
  ) p;
END;

CREATE TRIGGER command_events_invocation_settled AFTER UPDATE OF state ON command_invocations
WHEN NEW.state = 'settled' AND OLD.state <> 'settled'
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, parent_execution_id, invocation_id,
    request_id, command_id, state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT NEW.task_id, 'command.result', json_extract(s.result, '$.executionId'),
    s.parent_execution_id, NEW.invocation_id, NEW.request_id, NEW.command_id,
    COALESCE(json_extract(s.result, '$.status'), 'unknown'),
    json_object('commandId', NEW.command_id,
      'status', COALESCE(json_extract(s.result, '$.status'), 'unknown'),
      'errorCode', json_extract(s.result, '$.error.code'),
      'executionId', json_extract(s.result, '$.executionId'),
      'artifacts', COALESCE(json_array_length(s.result, '$.artifacts'), 0),
      'truncated', json(CASE WHEN json_extract(s.result, '$.truncated') THEN 'true' ELSE 'false' END),
      'replayed', json(CASE WHEN json_extract(s.result, '$.replayed') THEN 'true' ELSE 'false' END),
      'effect', json(CASE WHEN json_valid(NEW.effect) THEN NEW.effect END)),
    s.trace_id, NEW.invocation_id, s.parent_span_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT
      CASE WHEN json_valid(NEW.result) THEN NEW.result ELSE '{}' END AS result,
      (SELECT parent_execution_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS parent_execution_id,
      (SELECT trace_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS trace_id,
      (SELECT parent_span_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS parent_span_id
  ) s;
END;

CREATE TRIGGER command_events_invocation_effect AFTER UPDATE OF effect ON command_invocations
WHEN NEW.effect IS NOT NULL AND NEW.effect IS NOT OLD.effect AND json_valid(NEW.effect)
BEGIN
  INSERT INTO command_events (task_id, kind, parent_execution_id, invocation_id, request_id,
    command_id, state, detail, trace_id, span_id, parent_span_id, created_at)
  SELECT NEW.task_id, 'command.effect', s.parent_execution_id, NEW.invocation_id,
    NEW.request_id, NEW.command_id, NEW.state,
    json_object('commandId', NEW.command_id, 'effect', json(NEW.effect)),
    s.trace_id, NEW.invocation_id, s.parent_span_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT
      (SELECT parent_execution_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS parent_execution_id,
      (SELECT trace_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS trace_id,
      (SELECT parent_span_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS parent_span_id
  ) s;
END;

CREATE TABLE command_artifacts (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES command_tasks(id),
  project_id TEXT NOT NULL,
  invocation_id TEXT NOT NULL,
  producer TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
  mime_type TEXT NOT NULL,
  encoding TEXT NOT NULL CHECK (encoding IN ('utf8', 'base64')),
  display_name TEXT,
  redacted INTEGER NOT NULL DEFAULT 0 CHECK (redacted IN (0, 1)),
  state TEXT NOT NULL DEFAULT 'live' CHECK (state IN ('live', 'expired')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  expired_at TEXT
);

CREATE INDEX idx_command_artifacts_task ON command_artifacts(task_id, state);

CREATE INDEX idx_command_artifacts_sha ON command_artifacts(sha256, state);

CREATE INDEX idx_command_artifacts_invocation ON command_artifacts(invocation_id);

CREATE TRIGGER command_events_artifact_available AFTER INSERT ON command_artifacts
BEGIN
  INSERT INTO command_events (task_id, kind, parent_execution_id, invocation_id, command_id,
    state, detail, trace_id, span_id, created_at)
  SELECT NEW.task_id, 'artifact.available', s.parent_execution_id, NEW.invocation_id,
    NEW.producer, NEW.state,
    json_object('artifactId', NEW.id, 'sha256', NEW.sha256, 'sizeBytes', NEW.size_bytes,
      'mimeType', NEW.mime_type, 'encoding', NEW.encoding, 'producer', NEW.producer,
      'displayName', NEW.display_name,
      'redacted', json(CASE WHEN NEW.redacted THEN 'true' ELSE 'false' END),
      'expiresAt', NEW.expires_at),
    s.trace_id, NEW.invocation_id,
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  FROM (SELECT
      (SELECT parent_execution_id FROM command_events
       WHERE invocation_id = NEW.invocation_id AND kind = 'command.started') AS parent_execution_id,
      COALESCE(
        (SELECT trace_id FROM command_events
         WHERE invocation_id = NEW.invocation_id AND kind = 'command.started'),
        (SELECT r.trace_id FROM runtime_runs r JOIN command_tasks t ON t.run_id = r.id
         WHERE t.id = NEW.task_id)) AS trace_id
  ) s;
END;

CREATE TABLE command_artifact_pins (
  artifact_id TEXT NOT NULL REFERENCES command_artifacts(id),
  kind TEXT NOT NULL CHECK (kind IN ('recovery', 'issue')),
  reference TEXT NOT NULL,
  created_at TEXT NOT NULL,
  released_at TEXT,
  PRIMARY KEY (artifact_id, kind, reference)
);
