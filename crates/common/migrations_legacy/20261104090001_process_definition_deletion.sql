-- Retire reusable Workflow definitions while retaining their revisions and approvals.
ALTER TABLE process_definitions ADD COLUMN deleted_at TEXT;

-- A scheduled Task must not acquire a definition retired after target validation.
CREATE TRIGGER cron_task_definition_live_insert BEFORE INSERT ON cron_jobs
WHEN NEW.target_kind = 'task' AND json_valid(NEW.target_payload)
  AND EXISTS (SELECT 1 FROM process_definitions WHERE owner_id = (SELECT operator_id FROM operator WHERE singleton = 1) AND id = json_extract(NEW.target_payload, '$.workflow_id') AND deleted_at IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'Workflow definition is deleted'); END;

CREATE TRIGGER cron_task_definition_live_update BEFORE UPDATE OF target_kind, target_payload ON cron_jobs
WHEN NEW.target_kind = 'task' AND json_valid(NEW.target_payload)
  AND EXISTS (SELECT 1 FROM process_definitions WHERE owner_id = (SELECT operator_id FROM operator WHERE singleton = 1) AND id = json_extract(NEW.target_payload, '$.workflow_id') AND deleted_at IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'Workflow definition is deleted'); END;
