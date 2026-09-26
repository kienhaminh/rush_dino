-- Daily rollups of llm_call and tool_call spans by Epoch and purpose (tool
-- name for tool calls), kept after detailed spans expire. Unattributed
-- dimensions are stored as '' so the primary key dedupes.
CREATE TABLE trace_purpose_rollups (
  day TEXT NOT NULL,
  project_id TEXT NOT NULL DEFAULT '',
  agent_id TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  epoch_id TEXT NOT NULL DEFAULT '',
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
  PRIMARY KEY (day, project_id, agent_id, model, epoch_id, kind, purpose)
);
