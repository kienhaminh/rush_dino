CREATE TABLE library_pins (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  pinned_at TEXT NOT NULL,
  PRIMARY KEY (project_id, path)
);
