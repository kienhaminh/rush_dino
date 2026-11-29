-- Removes the Project concept. Command tasks bound to a Project's folders go with it, so
-- do the OpenUI panels whose only data was Projects. Memory and Dreaming keep one
-- install-wide scope: Project-scoped dream data is deleted, and every Project column goes.

-- Command tasks, their executions, artifacts and receipts lived inside Project folders.
DROP TABLE command_artifact_pins;
DROP TABLE command_events;
DROP TABLE command_execution_inputs;
DROP TABLE command_execution_reconciliations;
DROP TABLE command_invocations;
DROP TABLE command_script_calls;
DROP TABLE command_task_admissions;
DROP TABLE command_task_grants;
DROP TABLE command_verification_checks;
DROP TABLE command_scripts;
DROP TABLE command_verifications;
DROP TABLE command_workspace_snapshots;
DROP TABLE command_artifacts;
DROP TABLE command_executions;
DROP TABLE command_tasks;

DROP TABLE panel_states;

-- Project-scoped Dreaming data: records, changes, measurements and runs of every dream that
-- was not the global one, and global records that named a Project in their claim scope.
CREATE TEMP TABLE retired_records AS
  SELECT id FROM derived_records
  WHERE scope <> 'global' OR claim_scope LIKE 'project:%' OR target = 'project';
DELETE FROM guidance_measurements
  WHERE record_id IN (SELECT id FROM retired_records)
     OR dream_id IN (SELECT id FROM dream_runs WHERE scope <> 'global');
DELETE FROM dream_regression_cases
  WHERE record_id IN (SELECT id FROM retired_records)
     OR change_id IN (SELECT id FROM dream_changes WHERE scope <> 'global');
DELETE FROM derived_record_versions WHERE record_id IN (SELECT id FROM retired_records);
DELETE FROM dream_changes
  WHERE scope <> 'global' OR record_id IN (SELECT id FROM retired_records);
DELETE FROM derived_records WHERE id IN (SELECT id FROM retired_records);
DROP TABLE retired_records;
DELETE FROM dream_skill_skipped_observations WHERE scope <> 'global';
DELETE FROM dream_skill_proposals WHERE scope <> 'global';
DELETE FROM dream_skill_checkpoints WHERE scope <> 'global';
DELETE FROM dream_checkpoints WHERE scope <> 'global';

-- Observations are append-only; the Project ones and those a Project dream raised go.
DROP TRIGGER observations_no_delete;
DROP TRIGGER observations_no_update;
DROP INDEX idx_observations_scope_sequence;
DELETE FROM dream_skill_skipped_observations
  WHERE observation_id IN (
    SELECT id FROM observations
    WHERE project_id IS NOT NULL OR json_extract(evidence_json, '$.raisedFrom') IS NOT NULL);
DELETE FROM observations
  WHERE project_id IS NOT NULL OR json_extract(evidence_json, '$.raisedFrom') IS NOT NULL;
ALTER TABLE observations DROP COLUMN project_id;
CREATE INDEX idx_observations_sequence ON observations(sequence);
CREATE TRIGGER observations_no_delete
BEFORE DELETE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;
CREATE TRIGGER observations_no_update
BEFORE UPDATE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;

DELETE FROM dream_runs WHERE scope <> 'global';

-- Pinned instructions of a Project are deleted; the key is now (subject, attribute).
DELETE FROM pinned_instructions WHERE project_id IS NOT NULL;
DROP INDEX idx_pinned_instructions_active_key;
ALTER TABLE pinned_instructions DROP COLUMN project_id;
CREATE UNIQUE INDEX idx_pinned_instructions_active_key
  ON pinned_instructions(subject, attribute)
  WHERE superseded_by IS NULL AND removed_at IS NULL;

-- Traces and rollups carry no Project dimension.
ALTER TABLE trace_spans DROP COLUMN project_id;
CREATE TABLE trace_daily_aggregates_next (
  day TEXT NOT NULL,
  agent_id TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL,
  span_count INTEGER NOT NULL,
  failure_count INTEGER NOT NULL,
  failures_by_class_json TEXT NOT NULL,
  prompt_tokens INTEGER NOT NULL,
  completion_tokens INTEGER NOT NULL,
  cache_read_tokens INTEGER NOT NULL,
  cache_write_tokens INTEGER NOT NULL,
  cost_micro_usd INTEGER NOT NULL,
  latency_p50_ms INTEGER,
  latency_p95_ms INTEGER,
  latency_p99_ms INTEGER,
  created_at TEXT NOT NULL,
  PRIMARY KEY (day, agent_id, model, kind)
);
INSERT INTO trace_daily_aggregates_next
  SELECT day, agent_id, model, kind, SUM(span_count), SUM(failure_count), MIN(failures_by_class_json),
         SUM(prompt_tokens), SUM(completion_tokens), SUM(cache_read_tokens), SUM(cache_write_tokens),
         SUM(cost_micro_usd), MAX(latency_p50_ms), MAX(latency_p95_ms), MAX(latency_p99_ms),
         MIN(created_at)
  FROM trace_daily_aggregates GROUP BY day, agent_id, model, kind;
DROP TABLE trace_daily_aggregates;
ALTER TABLE trace_daily_aggregates_next RENAME TO trace_daily_aggregates;

CREATE TABLE trace_purpose_rollups_next (
  day TEXT NOT NULL,
  agent_id TEXT NOT NULL DEFAULT '',
  provider TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  epoch_id TEXT NOT NULL DEFAULT '',
  conversation_id TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL,
  purpose TEXT NOT NULL DEFAULT '',
  call_count INTEGER NOT NULL,
  turn_count INTEGER NOT NULL,
  failure_count INTEGER NOT NULL,
  failures_by_class_json TEXT NOT NULL,
  prompt_tokens INTEGER NOT NULL,
  completion_tokens INTEGER NOT NULL,
  cache_read_tokens INTEGER NOT NULL,
  cache_write_tokens INTEGER NOT NULL,
  cost_micro_usd INTEGER NOT NULL,
  latency_p50_ms INTEGER,
  latency_p95_ms INTEGER,
  latency_p99_ms INTEGER,
  prompt_breakdown_json TEXT NOT NULL,
  result_bytes INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  ttft_sum_ms INTEGER NOT NULL DEFAULT 0,
  ttft_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (day, agent_id, provider, model, epoch_id, conversation_id, kind, purpose)
);
INSERT INTO trace_purpose_rollups_next
  SELECT day, agent_id, provider, model, epoch_id, conversation_id, kind, purpose,
         SUM(call_count), SUM(turn_count), SUM(failure_count), MIN(failures_by_class_json),
         SUM(prompt_tokens), SUM(completion_tokens), SUM(cache_read_tokens), SUM(cache_write_tokens),
         SUM(cost_micro_usd), MAX(latency_p50_ms), MAX(latency_p95_ms), MAX(latency_p99_ms),
         MIN(prompt_breakdown_json), SUM(result_bytes), MIN(created_at), SUM(ttft_sum_ms),
         SUM(ttft_count)
  FROM trace_purpose_rollups
  GROUP BY day, agent_id, provider, model, epoch_id, conversation_id, kind, purpose;
DROP TABLE trace_purpose_rollups;
ALTER TABLE trace_purpose_rollups_next RENAME TO trace_purpose_rollups;

-- Conversations of a Project are not Main's: they go with their messages and Epoch bindings.
CREATE TEMP TABLE retired_conversations AS SELECT id FROM conversations WHERE project_id IS NOT NULL;
DELETE FROM messages WHERE conversation_id IN (SELECT id FROM retired_conversations);
DELETE FROM conversation_epoch_history WHERE conversation_id IN (SELECT id FROM retired_conversations);
DELETE FROM conversation_epochs WHERE conversation_id IN (SELECT id FROM retired_conversations);
DELETE FROM usage_metrics WHERE conversation_id IN (SELECT id FROM retired_conversations);
DELETE FROM user_notifications WHERE conversation_id IN (SELECT id FROM retired_conversations);
DELETE FROM conversations WHERE id IN (SELECT id FROM retired_conversations);
DROP TABLE retired_conversations;
DROP INDEX idx_conversations_project_updated;
ALTER TABLE conversations DROP COLUMN project_id;

DROP TABLE runtime_run_projects;
DROP TABLE project_folders;
DROP TABLE projects;
