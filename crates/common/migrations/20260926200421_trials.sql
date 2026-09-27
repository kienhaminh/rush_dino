-- One input run once against one Variant, in its own trial conversation.
CREATE TABLE trials (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  variant_id TEXT NOT NULL REFERENCES variants(id),
  repeat_index INTEGER NOT NULL,
  conversation_id TEXT NOT NULL,
  trace_id TEXT NOT NULL,
  workspace_path TEXT,
  status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'failed', 'stopped')),
  output TEXT,
  error TEXT,
  created_at TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT
);

CREATE INDEX idx_trials_input ON trials(input_id, variant_id, repeat_index);
