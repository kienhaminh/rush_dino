ALTER TABLE plan_run_epochs RENAME TO workflow_run_epochs;
ALTER TABLE workflow_run_epochs RENAME COLUMN plan_id TO workflow_id;
ALTER TABLE trace_spans RENAME COLUMN plan_id TO workflow_id;
DROP INDEX idx_trace_spans_plan;
CREATE INDEX idx_trace_spans_workflow ON trace_spans(workflow_id) WHERE workflow_id IS NOT NULL;

CREATE TABLE spend_ledger_workflow (
  reservation_id TEXT PRIMARY KEY NOT NULL,
  day TEXT NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN (
    'interactive', 'delegation', 'cron', 'inbox', 'workflow_node', 'background', 'experiment', 'task',
    'learning_review'
  )),
  source_id TEXT,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  decision TEXT NOT NULL CHECK (decision IN ('allow', 'warn')),
  estimated_tokens INTEGER NOT NULL CHECK (estimated_tokens >= 0),
  estimated_cost_micro_usd INTEGER NOT NULL CHECK (estimated_cost_micro_usd >= 0),
  status TEXT NOT NULL CHECK (status IN ('reserved', 'unknown', 'released', 'completed')),
  prompt_tokens INTEGER CHECK (prompt_tokens IS NULL OR prompt_tokens >= 0),
  completion_tokens INTEGER CHECK (completion_tokens IS NULL OR completion_tokens >= 0),
  actual_cost_micro_usd INTEGER CHECK (actual_cost_micro_usd IS NULL OR actual_cost_micro_usd >= 0),
  created_at TEXT NOT NULL,
  settled_at TEXT,
  project_id TEXT,
  metering TEXT NOT NULL DEFAULT 'usd' CHECK (metering IN ('usd', 'tokens'))
);

INSERT INTO spend_ledger_workflow (reservation_id, day, origin, source_id, provider, model, decision, estimated_tokens, estimated_cost_micro_usd, status, prompt_tokens, completion_tokens, actual_cost_micro_usd, created_at, settled_at, project_id, metering)
SELECT reservation_id, day, CASE origin WHEN 'plan_node' THEN 'workflow_node' ELSE origin END, source_id, provider, model, decision, estimated_tokens, estimated_cost_micro_usd, status, prompt_tokens, completion_tokens, actual_cost_micro_usd, created_at, settled_at, project_id, metering
FROM spend_ledger;
DROP TABLE spend_ledger;
ALTER TABLE spend_ledger_workflow RENAME TO spend_ledger;
CREATE INDEX idx_spend_ledger_day_status ON spend_ledger(day, status);
CREATE INDEX idx_spend_ledger_day_project ON spend_ledger(day, project_id);

UPDATE cron_jobs
SET target_kind = 'workflow_run',
    target_payload = json_remove(
        json_set(target_payload, '$.kind', 'workflow_run', '$.workflow_id', json_extract(target_payload, '$.plan_id')),
        '$.plan_id'
    )
WHERE target_kind = 'plan_run';

UPDATE trace_spans SET kind = 'workflow_run' WHERE kind = 'plan_run';
UPDATE trace_spans SET name = CASE name
    WHEN 'plan_run' THEN 'workflow_run'
    WHEN 'plan_node' THEN 'workflow_node'
    WHEN 'plan_paused' THEN 'workflow_paused'
END WHERE name IN ('plan_run', 'plan_node', 'plan_paused');
UPDATE trace_daily_aggregates SET kind = 'workflow_run' WHERE kind = 'plan_run';
UPDATE trace_purpose_rollups SET kind = 'workflow_run' WHERE kind = 'plan_run';
UPDATE trace_purpose_rollups SET purpose = 'workflow_node' WHERE purpose = 'plan_node';
UPDATE trace_spans SET attributes_json = json_set(attributes_json, '$.purpose', 'workflow_node')
WHERE json_valid(attributes_json) AND json_extract(attributes_json, '$.purpose') = 'plan_node';
UPDATE tool_logs SET tool_name = 'workflow' WHERE tool_name = 'plan';
UPDATE tool_invocations SET tool_name = 'workflow' WHERE tool_name = 'plan';

DROP TRIGGER works_admission_immutable;
DROP TRIGGER work_command_receipts_immutable;
DROP TRIGGER work_events_immutable;

UPDATE works
SET budget_limits_json = json_remove(json_set(budget_limits_json, '$.max_workflow_nodes', json_extract(budget_limits_json, '$.max_plan_nodes')), '$.max_plan_nodes')
WHERE json_valid(budget_limits_json) AND json_type(budget_limits_json, '$.max_plan_nodes') IS NOT NULL;

UPDATE work_command_receipts
SET response_json = json_remove(json_set(response_json, '$.workflowId', json_extract(response_json, '$.planId')), '$.planId')
WHERE json_valid(response_json) AND json_type(response_json, '$.planId') IS NOT NULL;

UPDATE work_command_receipts
SET response_json = json_remove(json_set(response_json, '$.workflowVersion', json_extract(response_json, '$.planVersion')), '$.planVersion')
WHERE json_valid(response_json) AND json_type(response_json, '$.planVersion') IS NOT NULL;

UPDATE work_command_receipts
SET response_json = json_set(response_json, '$.uiTarget', 'rushdino://workflows/' || substr(json_extract(response_json, '$.uiTarget'), length('rushdino://plans/') + 1))
WHERE json_valid(response_json) AND substr(json_extract(response_json, '$.uiTarget'), 1, length('rushdino://plans/')) = 'rushdino://plans/';

UPDATE work_events
SET payload_json = json_remove(json_set(payload_json, '$.workflowId', json_extract(payload_json, '$.planId')), '$.planId')
WHERE json_valid(payload_json) AND json_type(payload_json, '$.planId') IS NOT NULL;

UPDATE work_events
SET payload_json = json_remove(json_set(payload_json, '$.workflowVersion', json_extract(payload_json, '$.planVersion')), '$.planVersion')
WHERE json_valid(payload_json) AND json_type(payload_json, '$.planVersion') IS NOT NULL;

UPDATE work_events
SET payload_json = json_set(payload_json, '$.uiTarget', 'rushdino://workflows/' || substr(json_extract(payload_json, '$.uiTarget'), length('rushdino://plans/') + 1))
WHERE json_valid(payload_json) AND substr(json_extract(payload_json, '$.uiTarget'), 1, length('rushdino://plans/')) = 'rushdino://plans/';

UPDATE trace_spans
SET attributes_json = json_remove(json_set(attributes_json, '$.workflowId', json_extract(attributes_json, '$.planId')), '$.planId')
WHERE json_valid(attributes_json) AND json_type(attributes_json, '$.planId') IS NOT NULL;

UPDATE trace_spans
SET attributes_json = json_remove(json_set(attributes_json, '$.workflowVersion', json_extract(attributes_json, '$.planVersion')), '$.planVersion')
WHERE json_valid(attributes_json) AND json_type(attributes_json, '$.planVersion') IS NOT NULL;

UPDATE issues
SET last_evidence_json = json_remove(json_set(last_evidence_json, '$.workflowId', json_extract(last_evidence_json, '$.planId')), '$.planId')
WHERE json_valid(last_evidence_json) AND json_type(last_evidence_json, '$.planId') IS NOT NULL AND kind = 'spec_drift';

CREATE TRIGGER works_admission_immutable
BEFORE UPDATE OF command_id, request, objective, criteria_json, conversation_id,
  admission_json, budget_limits_json
ON works
BEGIN
  SELECT RAISE(ABORT, 'work admission snapshot is immutable');
END;

CREATE TRIGGER work_command_receipts_immutable
BEFORE UPDATE ON work_command_receipts
BEGIN
  SELECT RAISE(ABORT, 'work command receipts are immutable');
END;

CREATE TRIGGER work_events_immutable
BEFORE UPDATE ON work_events
BEGIN
  SELECT RAISE(ABORT, 'work events are immutable');
END;
