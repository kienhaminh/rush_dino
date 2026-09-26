CREATE TABLE spend_ledger (
  reservation_id TEXT PRIMARY KEY NOT NULL,
  day TEXT NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN ('interactive', 'delegation', 'cron', 'inbox', 'plan_node', 'background')),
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
  settled_at TEXT
);
CREATE INDEX idx_spend_ledger_day_status ON spend_ledger(day, status);
