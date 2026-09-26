-- Advisory blind model comparisons of one input's Trial outputs.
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
