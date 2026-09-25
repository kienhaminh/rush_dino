-- Retire the task dispatcher without deleting its task and matching history.
-- Only queued backlog and terminal rows can be archived automatically. Any
-- claimed, working, blocked, review, or unknown status requires explicit
-- operator cleanup before this migration may complete.
CREATE TABLE kanban_retirement_guard (id INTEGER);
CREATE TRIGGER kanban_retirement_drain BEFORE INSERT ON kanban_retirement_guard
WHEN EXISTS (
  SELECT 1 FROM kanban_tasks WHERE status NOT IN ('backlog', 'done', 'failed')
)
BEGIN SELECT RAISE(ABORT, 'drain or resolve existing kanban tasks before upgrading'); END;
INSERT INTO kanban_retirement_guard VALUES (1);
DROP TRIGGER kanban_retirement_drain;
DROP TABLE kanban_retirement_guard;

ALTER TABLE kanban_tasks RENAME TO archived_kanban_tasks;
ALTER TABLE archived_kanban_tasks ADD COLUMN archived_at TEXT;
ALTER TABLE archived_kanban_tasks ADD COLUMN archive_reason TEXT;
UPDATE archived_kanban_tasks
SET archived_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    archive_reason = 'Kanban dispatcher retired; original status and task data preserved';

ALTER TABLE agent_match_outcomes RENAME TO archived_kanban_match_outcomes;
ALTER TABLE agent_health_events RENAME TO archived_kanban_health_events;
