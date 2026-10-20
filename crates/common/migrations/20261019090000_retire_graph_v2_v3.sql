-- Retire Workflow graph schemaVersion 2 and 3 (ADR 0036). Revisions and their
-- graphs stay as durable history; only open executions are closed here.
CREATE TEMP TABLE retired_graph_works AS
SELECT w.owner_id, w.work_id, w.revision_id
FROM works w
JOIN workflow_revisions r ON r.revision_id = w.revision_id
WHERE w.state IN ('queued', 'executing', 'waiting_for_input', 'cancelling', 'unknown')
  AND json_valid(r.graph_json)
  AND json_extract(r.graph_json, '$.schemaVersion') IN (2, 3);

UPDATE workflow_attempts
SET status = 'failed',
    error = 'graph_schema_retired',
    completed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE status IN ('running', 'unknown')
  AND work_id IN (SELECT work_id FROM retired_graph_works);

UPDATE works
SET state = 'failed',
    reason = 'graph_schema_retired',
    paused_at = NULL,
    work_version = work_version + 1,
    event_cursor = event_cursor + 1,
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE work_id IN (SELECT work_id FROM retired_graph_works);

INSERT INTO work_events (owner_id, work_id, cursor, event_type, payload_json, created_at)
SELECT w.owner_id, w.work_id, w.event_cursor, 'workflow_state',
       json_object('state', 'failed', 'reason', 'graph_schema_retired', 'revisionId', w.revision_id),
       w.updated_at
FROM works w
WHERE w.work_id IN (SELECT work_id FROM retired_graph_works);

-- A schedule clones its source Workflow's graph on every run.
UPDATE cron_jobs
SET enabled = 0,
    last_error = 'graph_schema_retired: recreate this schedule from a schemaVersion 4 Workflow',
    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE enabled = 1
  AND work_id IN (
    SELECT w.work_id
    FROM works w
    JOIN workflow_revisions r ON r.revision_id = w.revision_id
    WHERE json_valid(r.graph_json)
      AND json_extract(r.graph_json, '$.schemaVersion') IN (2, 3)
  );

DROP TABLE retired_graph_works;
