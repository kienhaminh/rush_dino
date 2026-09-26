-- The operator's verdict on one input's Trial outputs; the latest replaces the previous.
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
