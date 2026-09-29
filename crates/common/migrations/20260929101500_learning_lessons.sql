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
