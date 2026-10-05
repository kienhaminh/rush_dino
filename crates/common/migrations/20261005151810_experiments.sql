CREATE TABLE experiments (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  archived_at TEXT
);

CREATE TABLE variants (
  id TEXT PRIMARY KEY,
  digest TEXT NOT NULL UNIQUE,
  spec_json TEXT NOT NULL,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  tokens_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  used_at TEXT
);

CREATE TABLE experiment_variants (
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  variant_id TEXT NOT NULL REFERENCES variants(id),
  name TEXT NOT NULL,
  added_at TEXT NOT NULL,
  archived_at TEXT,
  PRIMARY KEY (experiment_id, variant_id)
);

CREATE TABLE experiment_inputs (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  input TEXT NOT NULL,
  project_id TEXT,
  fixtures_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL
);

CREATE INDEX idx_experiment_inputs_experiment ON experiment_inputs(experiment_id, created_at);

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

CREATE TABLE trial_web_cache (
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  tool TEXT NOT NULL,
  request_key TEXT NOT NULL,
  response TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (input_id, tool, request_key)
);

CREATE TABLE trial_applies (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  trial_id TEXT NOT NULL REFERENCES trials(id),
  target_path TEXT NOT NULL,
  report_json TEXT NOT NULL,
  applied_at TEXT NOT NULL
);

CREATE INDEX idx_trial_applies_experiment ON trial_applies(experiment_id, applied_at);

CREATE TABLE trial_verdicts (
  input_id TEXT PRIMARY KEY REFERENCES experiment_inputs(id),
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  winner_trial_id TEXT REFERENCES trials(id),
  tie INTEGER NOT NULL DEFAULT 0 CHECK (tie IN (0, 1)),
  rejected_json TEXT NOT NULL DEFAULT '[]',
  note TEXT NOT NULL DEFAULT '',
  decided_at TEXT NOT NULL,
  CHECK (NOT (tie = 1 AND winner_trial_id IS NOT NULL))
);

CREATE TABLE trial_judgements (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  profile_id TEXT NOT NULL,
  model TEXT NOT NULL,
  flag TEXT,
  order_json TEXT NOT NULL,
  request TEXT NOT NULL,
  response TEXT,
  preferred_trial_id TEXT REFERENCES trials(id),
  tie INTEGER NOT NULL DEFAULT 0 CHECK (tie IN (0, 1)),
  reason TEXT,
  status TEXT NOT NULL CHECK (status IN ('completed', 'failed')),
  error TEXT,
  trace_id TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE INDEX idx_trial_judgements_input ON trial_judgements(input_id, created_at);

CREATE TABLE variant_promotions (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  variant_id TEXT NOT NULL REFERENCES variants(id),
  tier TEXT NOT NULL CHECK (tier IN ('low', 'high')),
  status TEXT NOT NULL CHECK (status IN ('pending', 'applied', 'rejected', 'reverted')),
  changes_json TEXT NOT NULL,
  verdict_input_ids_json TEXT NOT NULL,
  files_json TEXT NOT NULL DEFAULT '[]',
  digest_before TEXT,
  digest_after TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT,
  reverted_at TEXT
);

CREATE INDEX idx_variant_promotions_created ON variant_promotions(created_at DESC);
