-- Immutable input sets of a suite; each edit adds the next version.
CREATE TABLE suite_versions (
  suite_id TEXT NOT NULL REFERENCES benchmark_suites(id),
  version INTEGER NOT NULL CHECK (version >= 1),
  inputs_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (suite_id, version)
);
