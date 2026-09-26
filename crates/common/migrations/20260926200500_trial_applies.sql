-- Each time the operator applies a Trial's diff to the real workspace.
CREATE TABLE trial_applies (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  trial_id TEXT NOT NULL REFERENCES trials(id),
  target_path TEXT NOT NULL,
  report_json TEXT NOT NULL,
  applied_at TEXT NOT NULL
);

CREATE INDEX idx_trial_applies_experiment ON trial_applies(experiment_id, applied_at);
