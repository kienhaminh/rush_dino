-- Projects command events onto the span store: a `command` span per
-- invocation and a `script` or `process` span per execution, under the run's
-- trace, attributed to the task's project, conversation and Epoch. Unknown
-- executions and their reconciliations pin their spans against retention.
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
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested', 'awaiting_approval') THEN 'running'
      WHEN NEW.state = 'succeeded' THEN 'ok'
      ELSE 'error' END,
    failure_class = CASE NEW.state
      WHEN 'failed' THEN 'tool_error'
      WHEN 'expired' THEN 'timeout'
      WHEN 'cancelled' THEN 'cancelled'
      ELSE NULL END,
    ended_at = CASE
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested', 'awaiting_approval') THEN NULL
      ELSE NEW.created_at END,
    duration_ms = CASE
      WHEN NEW.state IN ('queued', 'running', 'cancel_requested', 'awaiting_approval') THEN duration_ms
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
