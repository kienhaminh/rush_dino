-- Projects verification events onto the span store: a `verification` span
-- under its `execution.verify` command span, carrying each check's result
-- and parenting the check's process span.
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
