CREATE TABLE prompt_epochs (
  id TEXT PRIMARY KEY,
  digest TEXT NOT NULL UNIQUE,
  layers_json TEXT NOT NULL,
  agents_json TEXT NOT NULL,
  tool_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE conversation_epochs (
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL,
  variant TEXT NOT NULL DEFAULT 'operator'
);

CREATE TABLE conversation_epoch_history (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);

CREATE INDEX idx_conversation_epoch_history ON conversation_epoch_history(conversation_id, bound_at);

CREATE TABLE plan_run_epochs (
  plan_id TEXT PRIMARY KEY,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);

CREATE TABLE epoch_retention_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  last_cleanup_json TEXT NOT NULL
);
