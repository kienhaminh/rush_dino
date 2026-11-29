-- Retires Project PM/Main coordination (ADR 0102). Keep Project metadata, folders,
-- work bindings and execution evidence; retired requests never resume as global chat.
UPDATE agent_messages
SET state = 'failed', failure_reason = 'Project coordination has been removed'
WHERE state IN ('pending', 'processing')
  AND id IN (SELECT message_id FROM project_requests);

WITH RECURSIVE retired(id) AS (
  SELECT id FROM runtime_runs
  WHERE source IN ('project_pm', 'project_main', 'project_synthesis')
     OR id IN (SELECT run_id FROM project_requests)
  UNION
  SELECT child.id FROM runtime_runs child JOIN retired parent ON child.parent_run_id = parent.id
)
UPDATE runtime_runs
SET state = 'aborted', abort_requested = 1, active_tool = NULL, queue_position = NULL,
    error = 'Project coordination has been removed',
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    completed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE id IN (SELECT id FROM retired) AND state NOT IN ('completed', 'failed', 'aborted');

DROP TABLE project_result_synthesis;
DROP TABLE project_result_messages;
DROP TABLE project_requests;
DROP TABLE project_team_members;
DROP TABLE project_pm;
