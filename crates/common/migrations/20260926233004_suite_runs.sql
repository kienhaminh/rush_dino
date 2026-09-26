-- One run of a suite version against an Experiment's Variants.
CREATE TABLE suite_runs (
  id TEXT PRIMARY KEY,
  suite_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  schedule_id TEXT REFERENCES suite_schedules(id),
  created_at TEXT NOT NULL,
  FOREIGN KEY (suite_id, version) REFERENCES suite_versions(suite_id, version)
);

CREATE INDEX idx_suite_runs_version ON suite_runs(suite_id, version, created_at);
