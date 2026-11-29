CREATE TABLE agent_loops (
  id TEXT PRIMARY KEY,
  agent_id TEXT NOT NULL,
  name TEXT NOT NULL,
  prompt TEXT NOT NULL,
  interval_secs INTEGER,
  cron_expr TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  model_tier TEXT,
  next_run_at TEXT,
  last_run_at TEXT,
  last_message_id TEXT,
  last_status TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_agent_loops_due
  ON agent_loops(enabled, next_run_at);

CREATE INDEX idx_agent_loops_agent
  ON agent_loops(agent_id, created_at DESC);
