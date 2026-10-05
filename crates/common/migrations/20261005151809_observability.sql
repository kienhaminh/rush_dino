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

CREATE TABLE trace_message_links (
  message_id TEXT PRIMARY KEY,
  trace_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_trace_message_links_trace ON trace_message_links(trace_id);

CREATE INDEX idx_trace_message_links_conversation ON trace_message_links(conversation_id);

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

CREATE TABLE trace_purpose_rollups (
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

CREATE TABLE tool_logs (
  id TEXT PRIMARY KEY,
  message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  tool_name TEXT NOT NULL,
  arguments TEXT NOT NULL,
  result TEXT NOT NULL,
  is_error INTEGER NOT NULL,
  duration_ms INTEGER,
  success INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL
);

CREATE TABLE tool_invocations (
  id TEXT PRIMARY KEY,
  tool_call_id TEXT NOT NULL,
  trace_id TEXT,
  span_id TEXT,
  conversation_id TEXT,
  agent_id TEXT NOT NULL,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  selection_source TEXT NOT NULL,
  tool_name TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('running', 'succeeded', 'failed', 'blocked')),
  failure_kind TEXT,
  failure_code TEXT,
  duration_ms INTEGER,
  repeat_count INTEGER NOT NULL DEFAULT 1,
  task_excerpt TEXT NOT NULL,
  arguments_excerpt TEXT NOT NULL,
  result_excerpt TEXT,
  judge_status TEXT NOT NULL CHECK(judge_status IN (
    'not_ready', 'pending', 'evaluated', 'unavailable', 'error', 'timeout', 'skipped'
  )),
  relevance REAL CHECK(relevance BETWEEN 0 AND 1),
  arguments_alignment REAL CHECK(arguments_alignment BETWEEN 0 AND 1),
  usefulness REAL CHECK(usefulness BETWEEN 0 AND 1),
  judge_model TEXT,
  rubric_version INTEGER,
  created_at TEXT NOT NULL,
  completed_at TEXT,
  judged_at TEXT
);

CREATE INDEX idx_tool_invocations_created ON tool_invocations(created_at);

CREATE INDEX idx_tool_invocations_call ON tool_invocations(tool_call_id);

CREATE INDEX idx_tool_invocations_trace ON tool_invocations(trace_id);

CREATE VIEW tool_metrics_effective AS
SELECT tool_call_id AS message_id, tool_name,
       status IN ('failed', 'blocked') AS is_error,
       status = 'succeeded' AS success,
       duration_ms, created_at
FROM tool_invocations WHERE status != 'running'
UNION ALL
SELECT message_id, tool_name, is_error, success, duration_ms, created_at
FROM tool_logs old
WHERE NOT EXISTS (
  SELECT 1 FROM tool_invocations current WHERE current.tool_call_id = old.message_id AND current.status != 'running'
);
