-- Daily rollups of trace_spans, kept after detailed spans expire (P1-A2).
-- Unattributed dimensions are stored as '' so the primary key dedupes.
CREATE TABLE trace_daily_aggregates (
  day TEXT NOT NULL,
  project_id TEXT NOT NULL DEFAULT '',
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
  PRIMARY KEY (day, project_id, agent_id, model, kind)
);
