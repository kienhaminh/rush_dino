-- Operator-enabled recurring suite runs against the current configuration.
CREATE TABLE suite_schedules (
  id TEXT PRIMARY KEY,
  suite_id TEXT NOT NULL REFERENCES benchmark_suites(id),
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  version INTEGER,
  interval_hours INTEGER NOT NULL CHECK (interval_hours >= 1),
  repeats INTEGER CHECK (repeats IS NULL OR repeats >= 1),
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  next_run_at TEXT,
  last_run_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_suite_schedules_due ON suite_schedules(enabled, next_run_at);
