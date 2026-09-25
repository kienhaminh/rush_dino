-- Preserve definitions and receipts before retiring their execution authority.
-- An in-flight legacy run must be drained by the old server before upgrading.
CREATE TABLE workflow_retirement_guard (id INTEGER);
CREATE TRIGGER workflow_retirement_drain BEFORE INSERT ON workflow_retirement_guard
WHEN EXISTS (SELECT 1 FROM workflow_runs WHERE status NOT IN ('succeeded','failed'))
  OR EXISTS (SELECT 1 FROM workflow_run_steps WHERE status NOT IN ('succeeded','failed','skipped'))
BEGIN SELECT RAISE(ABORT, 'drain existing workflow runs before upgrading'); END;
INSERT INTO workflow_retirement_guard VALUES (1);
DROP TRIGGER workflow_retirement_drain;
DROP TABLE workflow_retirement_guard;

ALTER TABLE workflows RENAME TO archived_workflows;
ALTER TABLE workflow_steps RENAME TO archived_workflow_steps;
ALTER TABLE workflow_runs RENAME TO archived_workflow_runs;
ALTER TABLE workflow_run_steps RENAME TO archived_workflow_run_steps;

-- Definitions with scripts or repository effects require explicit conversion
-- to supported capabilities. Never execute an old backlog as a new graph.
UPDATE cron_jobs SET state='paused', enabled=0, next_run_at=NULL, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE target_kind='workflow_run';

ALTER TABLE cron_jobs ADD COLUMN work_id TEXT;
ALTER TABLE cron_job_runs ADD COLUMN work_id TEXT;
