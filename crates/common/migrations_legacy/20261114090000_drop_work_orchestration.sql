-- Removes the retired Task, Workflow and process-definition module: its tables,
-- the triggers other tables kept for it, and the cron targets that started it.
DROP TRIGGER conversations_restrict_work_delete;
DROP TRIGGER cron_task_definition_live_insert;
DROP TRIGGER cron_task_definition_live_update;

DELETE FROM cron_jobs WHERE target_kind <> 'agent_turn';
ALTER TABLE cron_jobs DROP COLUMN work_id;
ALTER TABLE cron_job_runs DROP COLUMN work_id;
ALTER TABLE cron_job_runs DROP COLUMN task_id;

DROP INDEX idx_trace_spans_workflow;
ALTER TABLE trace_spans DROP COLUMN workflow_id;
ALTER TABLE trace_spans DROP COLUMN node_attempt_id;

DROP TABLE workflow_result_messages;
DROP TABLE work_events;
DROP TABLE work_command_receipts;
DROP TABLE work_project_context;
DROP TABLE workflow_template_run_bindings;
DROP TABLE workflow_template_call_receipts;
DROP TABLE workflow_template_versions;
DROP TABLE workflow_templates;
DROP TABLE workflow_script_bindings;
DROP TABLE workflow_attempts;
DROP TABLE workflow_revisions;
DROP TABLE workflow_run_epochs;
DROP TABLE project_workflows;
DROP TABLE works;

DROP TABLE task_planner_calls;
DROP TABLE task_script_batches;
DROP TABLE task_script_plans;
DROP TABLE task_preparation_calls;
DROP TABLE task_preparations;
DROP TABLE task_command_receipts;
DROP TABLE task_phases;
DROP TABLE tasks;

DROP TABLE process_approvals;
DROP TABLE process_revisions;
DROP TABLE process_definitions;
