CREATE TABLE learning_reviews (
  id TEXT PRIMARY KEY,
  project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  model TEXT,
  analyzed_episodes INTEGER NOT NULL,
  skipped_episodes INTEGER NOT NULL,
  rejected_findings INTEGER NOT NULL,
  corpus_hash TEXT NOT NULL,
  findings_json TEXT NOT NULL
);
CREATE INDEX idx_learning_reviews_project_created
  ON learning_reviews(project_id, created_at DESC);
CREATE INDEX idx_learning_reviews_project_corpus
  ON learning_reviews(project_id, corpus_hash, created_at DESC);

CREATE TABLE learning_issue_occurrences (
  issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  run_id TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY(issue_id, run_id)
);
CREATE INDEX idx_learning_issue_occurrences_run
  ON learning_issue_occurrences(run_id);

CREATE UNIQUE INDEX idx_global_learning_issue_key ON issues(kind, key)
  WHERE project_id IS NULL AND kind='learning_review';
