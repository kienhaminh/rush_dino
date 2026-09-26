-- Span store for chat-turn tracing (P1-A1).
-- Owns the trace_spans table. Later tickets fill the reserved columns
-- (plan_id, node_attempt_id, cron_job_id, project_id, agent_id, epoch_id,
-- failure_class, attributes_json, retention_pin) without schema changes.
CREATE TABLE trace_spans (
  span_id TEXT PRIMARY KEY,
  trace_id TEXT NOT NULL,
  parent_span_id TEXT,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  status TEXT NOT NULL,
  conversation_id TEXT,
  plan_id TEXT,
  node_attempt_id TEXT,
  cron_job_id TEXT,
  project_id TEXT,
  agent_id TEXT,
  epoch_id TEXT,
  failure_class TEXT,
  attributes_json TEXT,
  retention_pin INTEGER NOT NULL DEFAULT 0,
  provider TEXT,
  model TEXT,
  auth_method TEXT,
  prompt_tokens INTEGER,
  completion_tokens INTEGER,
  cache_read_tokens INTEGER,
  cache_write_tokens INTEGER,
  cost_micro_usd INTEGER,
  duration_ms INTEGER,
  input_excerpt TEXT,
  output_excerpt TEXT,
  started_at TEXT NOT NULL,
  ended_at TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX idx_trace_spans_trace ON trace_spans(trace_id, started_at);
CREATE INDEX idx_trace_spans_roots ON trace_spans(trace_id) WHERE parent_span_id IS NULL;
CREATE INDEX idx_trace_spans_conversation_created ON trace_spans(conversation_id, created_at DESC);
CREATE INDEX idx_trace_spans_plan ON trace_spans(plan_id) WHERE plan_id IS NOT NULL;
CREATE INDEX idx_trace_spans_agent ON trace_spans(agent_id) WHERE agent_id IS NOT NULL;
