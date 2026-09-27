CREATE TABLE library_files (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  root TEXT NOT NULL,
  size INTEGER NOT NULL,
  mtime_ns INTEGER NOT NULL,
  hash TEXT NOT NULL,
  indexed_at TEXT NOT NULL,
  PRIMARY KEY (project_id, path)
);

CREATE VIRTUAL TABLE library_fts USING fts5(
  project_id UNINDEXED,
  path UNINDEXED,
  content,
  tokenize = 'unicode61 remove_diacritics 2'
);
