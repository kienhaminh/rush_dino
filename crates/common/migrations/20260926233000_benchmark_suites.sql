-- Operator-named benchmark suites run against Variants as one Experiment.
CREATE TABLE benchmark_suites (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  archived_at TEXT
);
