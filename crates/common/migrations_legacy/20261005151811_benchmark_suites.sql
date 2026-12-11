CREATE TABLE benchmark_suites (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  archived_at TEXT,
  skill TEXT
);

CREATE UNIQUE INDEX idx_benchmark_suites_skill ON benchmark_suites(skill) WHERE skill IS NOT NULL;

CREATE TABLE suite_versions (
  suite_id TEXT NOT NULL REFERENCES benchmark_suites(id),
  version INTEGER NOT NULL CHECK (version >= 1),
  inputs_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (suite_id, version)
);

CREATE TABLE suite_web_fixtures (
  suite_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  position INTEGER NOT NULL,
  tool TEXT NOT NULL,
  request_key TEXT NOT NULL,
  response TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (suite_id, version, position, tool, request_key),
  FOREIGN KEY (suite_id, version) REFERENCES suite_versions(suite_id, version)
);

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

CREATE TABLE suite_run_inputs (
  run_id TEXT NOT NULL REFERENCES suite_runs(id),
  position INTEGER NOT NULL,
  input_id TEXT NOT NULL REFERENCES experiment_inputs(id),
  PRIMARY KEY (run_id, position)
);

CREATE INDEX idx_suite_run_inputs_input ON suite_run_inputs(input_id);
