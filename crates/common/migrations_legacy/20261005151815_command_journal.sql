CREATE TABLE command_events (
  cursor INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  execution_id TEXT,
  parent_execution_id TEXT,
  invocation_id TEXT,
  request_id TEXT,
  command_id TEXT,
  state TEXT,
  detail TEXT NOT NULL DEFAULT '{}',
  trace_id TEXT,
  span_id TEXT,
  parent_span_id TEXT,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_command_events_task ON command_events(task_id, cursor);

CREATE INDEX idx_command_events_execution ON command_events(execution_id, cursor);

CREATE INDEX idx_command_events_invocation ON command_events(invocation_id, kind);

CREATE TRIGGER command_events_append_only BEFORE UPDATE ON command_events
BEGIN
  SELECT RAISE(ABORT, 'command events are append-only');
END;

CREATE TRIGGER command_spans_invocation_started AFTER INSERT ON command_events
WHEN NEW.kind = 'command.started' AND NEW.trace_id IS NOT NULL
BEGIN
  INSERT OR IGNORE INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status,
    conversation_id, project_id, epoch_id, attributes_json, retention_pin, started_at, created_at)
  SELECT NEW.span_id, NEW.trace_id, NEW.parent_span_id, 'command', NEW.command_id, 'running',
    t.conversation_id, t.project_id,
    COALESCE(t.epoch_id, (SELECT epoch_id FROM conversation_epochs WHERE conversation_id = t.conversation_id)),
    json_object('taskId', NEW.task_id, 'invocationId', NEW.invocation_id,
      'requestId', NEW.request_id, 'eventCursor', NEW.cursor),
    0, NEW.created_at, NEW.created_at
  FROM command_tasks t WHERE t.id = NEW.task_id;
END;

CREATE TRIGGER command_spans_invocation_settled AFTER INSERT ON command_events
WHEN NEW.kind = 'command.result' AND NEW.span_id IS NOT NULL
BEGIN
  UPDATE trace_spans SET
    status = CASE WHEN NEW.state = 'failed' THEN 'error' ELSE 'ok' END,
    failure_class = CASE WHEN NEW.state = 'failed' THEN 'tool_error' ELSE failure_class END,
    ended_at = NEW.created_at,
    duration_ms = MAX(0, CAST((julianday(NEW.created_at) - julianday(started_at)) * 86400000 AS INTEGER)),
    attributes_json = json_patch(COALESCE(attributes_json, '{}'), json_object(
      'status', NEW.state, 'errorCode', json_extract(NEW.detail, '$.errorCode'),
      'executionId', NEW.execution_id, 'eventCursor', NEW.cursor))
  WHERE span_id = NEW.span_id AND kind = 'command';
END;

CREATE TRIGGER command_spans_execution_state AFTER INSERT ON command_events
WHEN NEW.kind = 'execution.state' AND NEW.trace_id IS NOT NULL
BEGIN
  INSERT OR IGNORE INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status,
    conversation_id, project_id, epoch_id, attributes_json, retention_pin, started_at, created_at)
  SELECT NEW.span_id, NEW.trace_id, NEW.parent_span_id,
    CASE json_extract(NEW.detail, '$.kind') WHEN 'script' THEN 'script' ELSE 'process' END,
    CASE json_extract(NEW.detail, '$.kind') WHEN 'script' THEN 'script' ELSE 'process' END,
    'running', t.conversation_id, t.project_id,
    COALESCE(t.epoch_id, (SELECT epoch_id FROM conversation_epochs WHERE conversation_id = t.conversation_id)),
    json_object('taskId', NEW.task_id, 'executionId', NEW.execution_id,
      'parentExecutionId', NEW.parent_execution_id, 'mode', json_extract(NEW.detail, '$.mode')),
    0, NEW.created_at, NEW.created_at
  FROM command_tasks t WHERE t.id = NEW.task_id;
  UPDATE trace_spans SET
    status = CASE
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested') THEN 'running'
      WHEN NEW.state = 'succeeded' THEN 'ok'
      ELSE 'error' END,
    failure_class = CASE NEW.state
      WHEN 'failed' THEN 'tool_error'
      WHEN 'expired' THEN 'timeout'
      WHEN 'cancelled' THEN 'cancelled'
      ELSE NULL END,
    ended_at = CASE
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested') THEN NULL
      ELSE NEW.created_at END,
    duration_ms = CASE
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested') THEN duration_ms
      ELSE MAX(0, CAST((julianday(NEW.created_at) - julianday(started_at)) * 86400000 AS INTEGER)) END,
    retention_pin = CASE
      WHEN NEW.state = 'unknown' OR json_extract(NEW.detail, '$.outcome') IS NOT NULL THEN 1
      ELSE retention_pin END,
    attributes_json = json_patch(COALESCE(attributes_json, '{}'), json_object(
      'state', NEW.state, 'version', json_extract(NEW.detail, '$.version'),
      'cleanup', json_extract(NEW.detail, '$.cleanup'),
      'outcome', json_extract(NEW.detail, '$.outcome'),
      'stopReason', json_extract(NEW.detail, '$.stopReason'),
      'exitCode', json_extract(NEW.detail, '$.exitCode'),
      'eventCursor', NEW.cursor))
  WHERE span_id = NEW.span_id AND kind IN ('script', 'process');
END;

CREATE TRIGGER command_spans_failed_children AFTER INSERT ON command_events
WHEN NEW.parent_execution_id IS NOT NULL AND NEW.kind IN ('script.call', 'execution.state')
BEGIN
  UPDATE trace_spans SET attributes_json = json_patch(COALESCE(attributes_json, '{}'), json_object(
    'failedChildren', (SELECT COUNT(*) FROM command_script_calls c
      LEFT JOIN command_executions x ON x.id = c.child_execution_id
      WHERE c.execution_id = NEW.parent_execution_id
        AND (c.status = 'failed' OR x.state IN ('failed', 'expired', 'cancelled', 'unknown')))))
  WHERE span_id = NEW.parent_execution_id AND kind = 'script';
END;

CREATE TRIGGER command_spans_reconciled AFTER INSERT ON command_events
WHEN NEW.kind = 'execution.reconciled' AND NEW.span_id IS NOT NULL
BEGIN
  UPDATE trace_spans SET retention_pin = 1,
    attributes_json = json_patch(COALESCE(attributes_json, '{}'), json_object(
      'reconciliationId', json_extract(NEW.detail, '$.reconciliationId'),
      'outcome', json_extract(NEW.detail, '$.outcome')))
  WHERE span_id = NEW.span_id;
END;

CREATE TRIGGER command_spans_verification_started AFTER INSERT ON command_events
WHEN NEW.kind = 'verification.started' AND NEW.trace_id IS NOT NULL
BEGIN
  INSERT OR IGNORE INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status,
    conversation_id, project_id, epoch_id, attributes_json, retention_pin, started_at, created_at)
  SELECT NEW.span_id, NEW.trace_id, NEW.parent_span_id, 'verification', 'verification', 'running',
    t.conversation_id, t.project_id,
    COALESCE(t.epoch_id, (SELECT epoch_id FROM conversation_epochs WHERE conversation_id = t.conversation_id)),
    json_object('taskId', NEW.task_id, 'verificationId', NEW.span_id,
      'requestId', NEW.request_id, 'taskVersion', json_extract(NEW.detail, '$.taskVersion'),
      'criteriaVersion', json_extract(NEW.detail, '$.criteriaVersion'),
      'checksSha256', json_extract(NEW.detail, '$.checksSha256'), 'eventCursor', NEW.cursor),
    0, NEW.created_at, NEW.created_at
  FROM command_tasks t WHERE t.id = NEW.task_id;
END;

CREATE TRIGGER command_spans_verification_check AFTER INSERT ON command_events
WHEN NEW.kind = 'verification.check' AND NEW.span_id IS NOT NULL
BEGIN
  UPDATE trace_spans SET attributes_json = json_patch(COALESCE(attributes_json, '{}'),
    json_object('checks', json_object(json_extract(NEW.detail, '$.checkId'), NEW.state)))
  WHERE span_id = NEW.span_id AND kind = 'verification';
  UPDATE trace_spans SET parent_span_id = NEW.span_id
  WHERE NEW.execution_id IS NOT NULL AND span_id = NEW.execution_id AND kind = 'process'
    AND EXISTS(SELECT 1 FROM trace_spans WHERE span_id = NEW.span_id);
END;

CREATE TRIGGER command_spans_verification_finished AFTER INSERT ON command_events
WHEN NEW.kind = 'verification.finished' AND NEW.span_id IS NOT NULL
BEGIN
  UPDATE trace_spans SET
    status = CASE WHEN NEW.state = 'passed' THEN 'ok' ELSE 'error' END,
    failure_class = CASE json_extract(NEW.detail, '$.outcome')
      WHEN 'expired' THEN 'timeout' ELSE failure_class END,
    ended_at = NEW.created_at,
    duration_ms = MAX(0, CAST((julianday(NEW.created_at) - julianday(started_at)) * 86400000 AS INTEGER)),
    attributes_json = json_patch(COALESCE(attributes_json, '{}'), json_object(
      'state', NEW.state, 'outcome', json_extract(NEW.detail, '$.outcome'),
      'taskState', json_extract(NEW.detail, '$.taskState'),
      'receiptSha256', json_extract(NEW.detail, '$.receiptSha256'), 'eventCursor', NEW.cursor))
  WHERE span_id = NEW.span_id AND kind = 'verification';
END;
