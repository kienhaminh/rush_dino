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

CREATE TABLE learning_lessons (
  id TEXT PRIMARY KEY,
  review_id TEXT NOT NULL REFERENCES learning_reviews(id),
  finding_id TEXT NOT NULL,
  target TEXT NOT NULL CHECK(target IN ('main_instructions','skill','knowledge','tool_usage')),
  target_name TEXT,
  instruction TEXT NOT NULL CHECK(length(trim(instruction)) BETWEEN 1 AND 1600),
  active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)),
  created_at TEXT NOT NULL,
  revoked_at TEXT
);

CREATE UNIQUE INDEX idx_learning_lessons_active_finding ON learning_lessons(review_id, finding_id) WHERE active=1;

CREATE TRIGGER learning_lessons_budget BEFORE INSERT ON learning_lessons
WHEN NEW.active=1 AND ((SELECT COUNT(*) FROM learning_lessons WHERE active=1)>=12
  OR (SELECT COALESCE(SUM(length(instruction)),0) FROM learning_lessons WHERE active=1)+length(NEW.instruction)>6000)
BEGIN SELECT RAISE(ABORT, 'learning lesson budget exceeded'); END;
