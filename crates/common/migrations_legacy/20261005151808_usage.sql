CREATE TABLE usage_metrics (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  auth_method TEXT,
  prompt_tokens INTEGER NOT NULL,
  completion_tokens INTEGER NOT NULL,
  total_tokens INTEGER NOT NULL,
  ttft_ms INTEGER,
  total_ms INTEGER,
  created_at TEXT NOT NULL,
  cache_read_tokens INTEGER,
  cache_write_tokens INTEGER,
  context_tokens INTEGER
);

CREATE INDEX idx_usage_metrics_conversation_created
  ON usage_metrics(conversation_id, created_at DESC);

CREATE TABLE spend_ledger (
  reservation_id TEXT PRIMARY KEY NOT NULL,
  day TEXT NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN (
    'interactive', 'delegation', 'cron', 'inbox', 'plan_node', 'background', 'experiment', 'task',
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

CREATE INDEX idx_spend_ledger_day_status ON spend_ledger(day, status);

CREATE INDEX idx_spend_ledger_day_project ON spend_ledger(day, project_id);

CREATE TABLE service_usage (
  id INTEGER PRIMARY KEY,
  service TEXT NOT NULL,
  operation TEXT NOT NULL,
  estimated_cost_usd REAL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX idx_service_usage_created_at ON service_usage(created_at);

CREATE TABLE subscription_quota_cache (
  profile_id TEXT PRIMARY KEY,
  fingerprint TEXT NOT NULL,
  attempted_at INTEGER NOT NULL,
  observed_at TEXT,
  snapshot TEXT,
  last_error TEXT
);
