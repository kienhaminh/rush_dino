-- Append-only Observations (ADR 0035). `project_id` is the scope: NULL is global. It has no
-- foreign key, so deleting a Project neither deletes its Observations nor makes them global.
CREATE TABLE observations (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  source_id TEXT NOT NULL UNIQUE,
  project_id TEXT,
  provenance TEXT NOT NULL CHECK (provenance IN ('user', 'system', 'agent', 'third_party')),
  kind TEXT NOT NULL CHECK (kind IN ('feedback', 'correction', 'trace', 'agent_note', 'question_answer', 'rejection')),
  signal TEXT,
  content TEXT NOT NULL,
  evidence_json TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL
);

CREATE INDEX idx_observations_scope_sequence ON observations(project_id, sequence);

CREATE TRIGGER observations_no_update
BEFORE UPDATE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;

CREATE TRIGGER observations_no_delete
BEFORE DELETE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;
