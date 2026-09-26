-- Cohort comparisons filter by provider and conversation after detailed spans
-- expire, so both become rollup dimensions ('' when unattributed).
CREATE TABLE trace_purpose_rollups_next (
  day TEXT NOT NULL,
  project_id TEXT NOT NULL DEFAULT '',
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
  PRIMARY KEY (day, project_id, agent_id, provider, model, epoch_id, conversation_id, kind, purpose)
);
INSERT INTO trace_purpose_rollups_next (day, project_id, agent_id, model, epoch_id, kind, purpose,
  call_count, turn_count, failure_count, failures_by_class_json, prompt_tokens, completion_tokens,
  cache_read_tokens, cache_write_tokens, cost_micro_usd, latency_p50_ms, latency_p95_ms,
  latency_p99_ms, prompt_breakdown_json, result_bytes, created_at)
SELECT day, project_id, agent_id, model, epoch_id, kind, purpose, call_count, turn_count,
  failure_count, failures_by_class_json, prompt_tokens, completion_tokens, cache_read_tokens,
  cache_write_tokens, cost_micro_usd, latency_p50_ms, latency_p95_ms, latency_p99_ms,
  prompt_breakdown_json, result_bytes, created_at
FROM trace_purpose_rollups;
DROP TABLE trace_purpose_rollups;
ALTER TABLE trace_purpose_rollups_next RENAME TO trace_purpose_rollups;
