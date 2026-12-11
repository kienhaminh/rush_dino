CREATE TABLE specs (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  title TEXT NOT NULL,
  created_at TEXT NOT NULL,
  retired_at TEXT,
  UNIQUE(project_id, slug)
);

CREATE TABLE spec_revisions (
  id TEXT PRIMARY KEY,
  spec_id TEXT NOT NULL REFERENCES specs(id) ON DELETE CASCADE,
  number INTEGER,
  base_number INTEGER,
  state TEXT NOT NULL CHECK (state IN ('draft', 'submitted', 'approved', 'superseded', 'rejected')),
  content TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  author TEXT NOT NULL,
  note TEXT,
  submitted_at TEXT,
  decided_by TEXT,
  decided_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE(spec_id, number)
);

CREATE UNIQUE INDEX idx_spec_revisions_open ON spec_revisions(spec_id) WHERE state IN ('draft', 'submitted');

CREATE UNIQUE INDEX idx_spec_revisions_current ON spec_revisions(spec_id) WHERE state = 'approved';

CREATE TABLE issues (
  id TEXT PRIMARY KEY,
  project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  occurrences INTEGER NOT NULL,
  last_evidence_json TEXT NOT NULL,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  UNIQUE(project_id, kind, key)
);

CREATE UNIQUE INDEX idx_global_learning_issue_key ON issues(kind, key)
  WHERE project_id IS NULL AND kind='learning_review';
