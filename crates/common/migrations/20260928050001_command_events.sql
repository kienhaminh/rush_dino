-- Append-only execution events per task. The cursor is the only order a
-- reader resumes from; rows are written by triggers in the same transaction
-- as the change they describe and hold IDs, states and codes, never
-- arguments or output. Span retention never touches them.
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
