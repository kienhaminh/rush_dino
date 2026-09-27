-- Records a command event for every invocation, recorded effect, execution,
-- script call, artifact, approval and reconciliation change, so no write path
-- can skip one.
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

CREATE TRIGGER command_events_approval_created AFTER INSERT ON command_approvals
BEGIN
  INSERT INTO command_events (task_id, kind, invocation_id, request_id, command_id, state,
    detail, trace_id, created_at)
  VALUES (NEW.task_id, 'approval.state', NEW.invocation_id, NEW.request_id, NEW.command_id,
    NEW.state,
    json_object('approvalId', NEW.id, 'kind', NEW.kind, 'commandId', NEW.command_id,
      'state', NEW.state, 'version', NEW.version, 'expiresAt', NEW.expires_at,
      'decidedAt', NEW.decided_at),
    (SELECT r.trace_id FROM runtime_runs r WHERE r.id = NEW.run_id),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;

CREATE TRIGGER command_events_approval_changed AFTER UPDATE ON command_approvals
WHEN NEW.state <> OLD.state OR NEW.version <> OLD.version
BEGIN
  INSERT INTO command_events (task_id, kind, execution_id, invocation_id, request_id,
    command_id, state, detail, trace_id, created_at)
  VALUES (NEW.task_id, 'approval.state', NEW.execution_id, NEW.invocation_id, NEW.request_id,
    NEW.command_id, NEW.state,
    json_object('approvalId', NEW.id, 'kind', NEW.kind, 'commandId', NEW.command_id,
      'state', NEW.state, 'version', NEW.version, 'expiresAt', NEW.expires_at,
      'decidedAt', NEW.decided_at),
    (SELECT r.trace_id FROM runtime_runs r WHERE r.id = NEW.run_id),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;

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
