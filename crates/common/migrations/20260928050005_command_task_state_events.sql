-- Records a command event for every task lifecycle change, under the run's
-- trace.
CREATE TRIGGER command_events_task_state AFTER UPDATE OF state ON command_tasks
WHEN NEW.state <> OLD.state
BEGIN
  INSERT INTO command_events (task_id, kind, state, detail, trace_id, created_at)
  VALUES (NEW.id, 'task.state', NEW.state,
    json_object('state', NEW.state, 'priorState', OLD.state, 'version', NEW.version),
    (SELECT trace_id FROM runtime_runs WHERE id = NEW.run_id),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
END;
