CREATE TABLE specs (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  title TEXT NOT NULL,
  created_at TEXT NOT NULL,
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
