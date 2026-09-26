-- Inputs the operator runs against an Experiment's Variants.
CREATE TABLE experiment_inputs (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  input TEXT NOT NULL,
  project_id TEXT,
  fixtures_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL
);

CREATE INDEX idx_experiment_inputs_experiment ON experiment_inputs(experiment_id, created_at);
