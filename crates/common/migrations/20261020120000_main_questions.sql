-- Questions team agents asked Main (ADR 0035, #320): the log dreams read. `project_id` is the
-- scope (NULL is global). `status` is `answered` (from Memory or by the user), `escalated` while
-- the user's answer is awaited, or `unanswered` when the user dismissed it. `question_key` is
-- the normalized question; a question escalates to the user at most once per scope.
CREATE TABLE main_questions (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  project_id TEXT,
  agent_id TEXT NOT NULL,
  conversation_id TEXT,
  run_id TEXT,
  question TEXT NOT NULL,
  question_key TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('answered', 'escalated', 'unanswered')),
  answer TEXT,
  provenance TEXT CHECK (provenance IN ('user', 'system', 'agent', 'third_party')),
  sources_json TEXT NOT NULL DEFAULT '[]',
  input_request_id TEXT,
  created_at TEXT NOT NULL,
  answered_at TEXT
);

CREATE INDEX idx_main_questions_scope ON main_questions(project_id, question_key);

CREATE UNIQUE INDEX idx_main_questions_escalated
  ON main_questions(IFNULL(project_id, ''), question_key)
  WHERE input_request_id IS NOT NULL;
