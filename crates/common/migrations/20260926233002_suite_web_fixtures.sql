-- First web response recorded for each request of a suite input, replayed on every later run.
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
