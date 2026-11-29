-- Serialize update admission with every durable work start; leases expire after updater failure (ADR 0077).
CREATE TABLE update_maintenance (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  generation INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);

CREATE TRIGGER update_gate_runtime_runs_insert
BEFORE INSERT ON runtime_runs
WHEN NEW.state NOT IN ('completed','failed','aborted')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_runtime_runs_update
BEFORE UPDATE OF state ON runtime_runs
WHEN NEW.state NOT IN ('completed','failed','aborted') AND NOT (OLD.state NOT IN ('completed','failed','aborted'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_works_insert
BEFORE INSERT ON works
WHEN NEW.state IN ('queued','executing','cancelling','unknown')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_works_update
BEFORE UPDATE OF state ON works
WHEN NEW.state IN ('queued','executing','cancelling','unknown') AND NOT (OLD.state IN ('queued','executing','cancelling','unknown'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_workflow_attempts_insert
BEFORE INSERT ON workflow_attempts
WHEN NEW.status IN ('running','unknown')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_workflow_attempts_update
BEFORE UPDATE OF status ON workflow_attempts
WHEN NEW.status IN ('running','unknown') AND NOT (OLD.status IN ('running','unknown'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_command_executions_insert
BEFORE INSERT ON command_executions
WHEN NEW.state IN ('queued','running','cancel_requested','unknown')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_command_executions_update
BEFORE UPDATE OF state ON command_executions
WHEN NEW.state IN ('queued','running','cancel_requested','unknown') AND NOT (OLD.state IN ('queued','running','cancel_requested','unknown'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_cron_job_runs_insert
BEFORE INSERT ON cron_job_runs
WHEN NEW.status IN ('running')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_cron_job_runs_update
BEFORE UPDATE OF status ON cron_job_runs
WHEN NEW.status IN ('running') AND NOT (OLD.status IN ('running'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_dream_runs_insert
BEFORE INSERT ON dream_runs
WHEN NEW.status IN ('running')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_dream_runs_update
BEFORE UPDATE OF status ON dream_runs
WHEN NEW.status IN ('running') AND NOT (OLD.status IN ('running'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_tasks_insert
BEFORE INSERT ON tasks
WHEN NEW.state IN ('planning','running','cancelling')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_tasks_update
BEFORE UPDATE OF state ON tasks
WHEN NEW.state IN ('planning','running','cancelling') AND NOT (OLD.state IN ('planning','running','cancelling'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_task_planner_calls_insert
BEFORE INSERT ON task_planner_calls
WHEN NEW.state IN ('planning')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_task_planner_calls_update
BEFORE UPDATE OF state ON task_planner_calls
WHEN NEW.state IN ('planning') AND NOT (OLD.state IN ('planning'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;
