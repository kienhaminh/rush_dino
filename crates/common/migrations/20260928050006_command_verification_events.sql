-- Records a command event when a verification starts, for each check it
-- records, binds to an execution or settles, and when it settles. Events hold
-- IDs, codes and digests, never check definitions or receipt bodies.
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
