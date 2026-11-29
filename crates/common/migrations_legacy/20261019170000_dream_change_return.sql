-- A retired Guidance item returns when its Issue recurs (ADR 0035, #317): `dream_changes`
-- accepts the `return` operation. SQLite cannot alter a CHECK, so the table is rebuilt, with
-- `dream_regression_cases`, which references it, set aside and restored around the rebuild.
CREATE TABLE dream_regression_cases_kept AS SELECT * FROM dream_regression_cases;
DROP TABLE dream_regression_cases;

CREATE TABLE dream_changes_next (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  scope TEXT NOT NULL,
  operation TEXT NOT NULL CHECK (operation IN ('add', 'merge', 'split', 'rephrase', 'retire', 'return', 'flag_conflict', 'reclassify', 'attach', 'near_collision')),
  record_id TEXT REFERENCES derived_records(id),
  inputs_json TEXT NOT NULL DEFAULT '[]',
  base_version INTEGER,
  text TEXT,
  detail_json TEXT NOT NULL DEFAULT '{}',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'applied', 'approved', 'rejected', 'dropped', 'logged')),
  reason TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT,
  gate TEXT CHECK (gate IN ('auto', 'approval')),
  gate_reason TEXT,
  undone_at TEXT,
  decided_by TEXT CHECK (decided_by IN ('operator', 'expiry'))
);

INSERT INTO dream_changes_next (id, dream_id, scope, operation, record_id, inputs_json, base_version,
  text, detail_json, evidence_json, status, reason, created_at, decided_at, gate, gate_reason,
  undone_at, decided_by)
SELECT id, dream_id, scope, operation, record_id, inputs_json, base_version, text, detail_json,
  evidence_json, status, reason, created_at, decided_at, gate, gate_reason, undone_at, decided_by
FROM dream_changes ORDER BY rowid;

DROP TABLE dream_changes;
ALTER TABLE dream_changes_next RENAME TO dream_changes;
CREATE INDEX idx_dream_changes_scope ON dream_changes(scope, created_at);

CREATE TABLE dream_regression_cases (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  change_id TEXT NOT NULL REFERENCES dream_changes(id),
  episode TEXT NOT NULL,
  applies INTEGER NOT NULL CHECK (applies IN (0, 1)),
  model TEXT NOT NULL,
  created_at TEXT NOT NULL
);
INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, created_at)
SELECT id, record_id, change_id, episode, applies, model, created_at
FROM dream_regression_cases_kept ORDER BY rowid;
DROP TABLE dream_regression_cases_kept;
