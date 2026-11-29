-- Derived Memory records and Guidance items, which only dreams write, with their versions and
-- the journal of dream changes (ADR 0035). Nothing here is deleted: a replaced or rejected
-- record keeps its row and its versions.
CREATE TABLE derived_records (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('memory', 'guidance')),
  subject TEXT NOT NULL,
  attribute TEXT NOT NULL,
  claim_scope TEXT NOT NULL,
  polarity TEXT NOT NULL CHECK (polarity IN ('positive', 'negative')),
  conditions TEXT NOT NULL DEFAULT '',
  target TEXT,
  tier TEXT NOT NULL DEFAULT 'short_term' CHECK (tier IN ('short_term', 'long_term')),
  text TEXT NOT NULL,
  qualifiers_json TEXT NOT NULL DEFAULT '[]',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'active', 'rejected', 'dropped', 'superseded', 'retired')),
  version INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_derived_records_key ON derived_records(scope, subject, attribute);

CREATE TABLE derived_record_versions (
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  version INTEGER NOT NULL,
  text TEXT NOT NULL,
  qualifiers_json TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  change_id TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (record_id, version)
);

CREATE TABLE dream_changes (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  scope TEXT NOT NULL,
  operation TEXT NOT NULL CHECK (operation IN ('add', 'merge', 'split', 'rephrase', 'retire', 'flag_conflict', 'reclassify', 'attach', 'near_collision')),
  record_id TEXT REFERENCES derived_records(id),
  inputs_json TEXT NOT NULL DEFAULT '[]',
  base_version INTEGER,
  text TEXT,
  detail_json TEXT NOT NULL DEFAULT '{}',
  evidence_json TEXT NOT NULL DEFAULT '[]',
  status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'applied', 'approved', 'rejected', 'dropped', 'logged')),
  reason TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT
);

CREATE INDEX idx_dream_changes_scope ON dream_changes(scope, created_at);

-- Comprehension cases a Guidance item passed; rerun when the runtime model changes.
CREATE TABLE dream_regression_cases (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  change_id TEXT NOT NULL REFERENCES dream_changes(id),
  episode TEXT NOT NULL,
  applies INTEGER NOT NULL CHECK (applies IN (0, 1)),
  model TEXT NOT NULL,
  created_at TEXT NOT NULL
);
