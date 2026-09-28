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
  judge_status TEXT NOT NULL CHECK(judge_status IN ('not_ready', 'pending', 'evaluated', 'unavailable', 'error', 'timeout', 'skipped')),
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
