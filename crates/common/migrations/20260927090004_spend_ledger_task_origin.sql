-- Command tasks are metered under their own `task` origin.
CREATE TABLE spend_ledger_next (
  reservation_id TEXT PRIMARY KEY NOT NULL,
  day TEXT NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN ('interactive', 'delegation', 'cron', 'inbox', 'plan_node', 'background', 'experiment', 'task')),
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
INSERT INTO spend_ledger_next (reservation_id, day, origin, source_id, provider, model, decision,
  estimated_tokens, estimated_cost_micro_usd, status, prompt_tokens, completion_tokens,
  actual_cost_micro_usd, created_at, settled_at, project_id, metering)
SELECT reservation_id, day, origin, source_id, provider, model, decision,
  estimated_tokens, estimated_cost_micro_usd, status, prompt_tokens, completion_tokens,
  actual_cost_micro_usd, created_at, settled_at, project_id, metering
FROM spend_ledger;
DROP TABLE spend_ledger;
ALTER TABLE spend_ledger_next RENAME TO spend_ledger;
CREATE INDEX idx_spend_ledger_day_status ON spend_ledger(day, status);
CREATE INDEX idx_spend_ledger_day_project ON spend_ledger(day, project_id);
